import { Box3, Object3D, Quaternion, Vector3 } from "three";

type Vec3 = [number, number, number];
export type Action = "left" | "right" | "up" | "down" | "interact" | "idle";
type Capability = "state" | "entities" | "screenshot" | "input" | "reset" | "metrics" | "logs" | "seed";
type LogLevel = "info" | "warn" | "error";
type Metric = { value: number; unit: string; source: "measured" | "estimate" };
type JsonScalar = string | number | boolean | null;
type RecordData = Record<string, unknown>;

export interface TrackedEntity {
  id: string;
  name: string;
  object: Object3D;
  components: string[];
}

export interface RuntimeOptions {
  development: boolean;
  url: string;
  pairingCode: string;
  projectId: string;
  buildId: string;
  engine?: string;
  runtimeId?: string;
  role?: "game" | "client" | "server" | "test_player";
  state?: () => Record<string, JsonScalar>;
  entities?: () => TrackedEntity[];
  screenshot?: HTMLCanvasElement;
  input?: boolean;
  reset?: () => void;
  seed?: (seed: number) => void;
  metrics?: () => Record<string, Metric>;
  logs?: boolean;
  onStatus?: (status: "connecting" | "connected" | "disconnected" | "rejected") => void;
}

type Request = { id: string; deadline: number };
type Input = Request & { steps: { action: Action; frames: number }[]; index: number; remaining: number; processed: number };
type Capture = Request & { width: number; height: number };
type Log = { sequence: number; timestamp_ms: number; level: LogLevel; message: string };

const actions: Record<Action, true> = { left: true, right: true, up: true, down: true, interact: true, idle: true };

function object(value: unknown): value is RecordData {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

function action(value: unknown): value is Action {
  return typeof value === "string" && Object.hasOwn(actions, value);
}

function integer(value: unknown, min: number, max: number): value is number {
  return typeof value === "number" && Number.isSafeInteger(value) && value >= min && value <= max;
}

function isVec3(value: unknown): value is Vec3 {
  return Array.isArray(value) && value.length === 3 && value.every((part: unknown) => typeof part === "number" && Number.isFinite(part));
}

export class GameRuntimeAdapter {
  readonly runtimeId: string;
  private readonly advertised: Capability[] = [];
  private readonly negotiated = new Set<string>();
  private socket: WebSocket | undefined;
  private currentInput: Input | undefined;
  private capture: Capture | undefined;
  private frame = 0;
  private logs: Log[] = [];
  private sequence = 0;
  private reconnect: ReturnType<typeof setTimeout> | undefined;
  private heartbeat: ReturnType<typeof setInterval> | undefined;
  private delay = 250;
  private stopped = false;
  private readonly url: URL;
  private readonly options: Omit<RuntimeOptions, "pairingCode">;
  private credential: string;

  constructor(options: RuntimeOptions) {
    const { pairingCode, ...hooks } = options;
    this.options = hooks;
    this.url = new URL(options.url);
    if (!options.development || this.url.protocol !== "ws:" || !["127.0.0.1", "localhost", "[::1]"].includes(this.url.hostname)
        || !this.url.port || this.url.pathname !== "/runtime" || this.url.search || this.url.hash || this.url.username || this.url.password
        || !/^grmp_[a-f0-9]{64}$/.test(pairingCode)) {
      throw new Error("Runtime adapter requires explicit development mode, a loopback bridge, and a valid pairing code");
    }
    this.credential = pairingCode;
    this.runtimeId = options.runtimeId ?? crypto.randomUUID();
    for (const name of ["state", "entities", "screenshot", "input", "reset", "metrics", "logs", "seed"] satisfies Capability[]) {
      if (options[name]) {
        this.advertised.push(name);
      }
    }
    this.connect();
  }

  dispose(): void {
    this.stopped = true;
    this.credential = "";
    clearTimeout(this.reconnect);
    this.release();
    this.socket?.close();
  }

  private release(): void {
    clearInterval(this.heartbeat);
    this.currentInput = undefined;
    this.capture = undefined;
    this.negotiated.clear();
  }

  private connect(): void {
    this.options.onStatus?.("connecting");
    const socket = new WebSocket(this.url);
    this.socket = socket;
    socket.onopen = () => this.send({
      type: "register", version: 1, token: this.credential, runtime_id: this.runtimeId,
      project_id: this.options.projectId, engine: this.options.engine ?? "three", build_id: this.options.buildId,
      role: this.options.role ?? "game", capabilities: this.advertised,
    });
    socket.onmessage = (event) => {
      const text: unknown = event.data;
      if (typeof text !== "string" || text.length > 32768) {
        socket.close();
        return;
      }
      try {
        const message: unknown = JSON.parse(text);
        if (!object(message)) {
          socket.close();
          return;
        }
        this.receive(message);
      } catch {
        socket.close();
      }
    };
    socket.onclose = () => {
      this.release();
      if (!this.stopped) {
        this.options.onStatus?.("disconnected");
        this.reconnect = setTimeout(() => this.connect(), this.delay);
        this.delay = Math.min(this.delay * 2, 4000);
      }
    };
  }

  private send(message: object): void {
    if (this.socket?.readyState === WebSocket.OPEN) {
      if (this.socket.bufferedAmount > 4 * 1024 * 1024) {
        this.socket.close();
        return;
      }
      this.socket.send(JSON.stringify(message));
    }
  }

  private receive(message: RecordData): void {
    if (message.type === "registered" && message.version === 1 && message.runtime_id === this.runtimeId && Array.isArray(message.capabilities)) {
      const reconnect = message.reconnect_token;
      if (this.credential.startsWith("grmp_")) {
        if (typeof reconnect !== "string" || !/^grms_[a-f0-9]{64}$/.test(reconnect)) {
          this.dispose();
          this.options.onStatus?.("rejected");
          return;
        }
        this.credential = reconnect;
      }
      for (const capability of message.capabilities) {
        if (typeof capability === "string") {
          this.negotiated.add(capability);
        }
      }
      clearInterval(this.heartbeat);
      this.heartbeat = setInterval(() => this.send({ type: "heartbeat" }), 3000);
      this.delay = 250;
      this.options.onStatus?.("connected");
    } else if (message.type === "error") {
      const error = message.error;
      if (object(error) && error.code === "busy") {
        this.socket?.close();
      } else {
        this.dispose();
        this.options.onStatus?.("rejected");
      }
    } else if (message.type === "cancel") {
      if (this.currentInput?.id === message.id) {
        this.currentInput = undefined;
      }
      if (this.capture?.id === message.id) {
        this.capture = undefined;
      }
    } else if (message.type === "request" && typeof message.id === "string" && integer(message.timeout_ms, 1, 12000) && object(message.command)) {
      const request = { id: message.id, deadline: performance.now() + message.timeout_ms };
      try {
        this.command(request, message.command);
      } catch {
        this.error(request.id, "runtime", "game hook failed");
      }
    } else {
      this.socket?.close();
    }
  }

  private ok(id: string, kind: Capability, value: object): void {
    this.send({ type: "response", id, response: { status: "ok", data: { kind, value } } });
  }

  private error(id: string, code: string, message: string): void {
    this.send({ type: "response", id, response: { status: "error", error: { code, message } } });
  }

  private command(request: Request, command: RecordData): void {
    const { id } = request;
    const op = command.operation;
    if (typeof op !== "string" || !this.negotiated.has(op)) {
      this.error(id, "unsupported_capability", "capability was not negotiated");
      return;
    }
    if (this.currentInput || this.capture) {
      this.error(id, "busy", "another operation is in progress");
      return;
    }
    const time = { timestamp_ms: Date.now(), frame: this.frame };
    switch (op) {
      case "state":
        this.ok(id, op, { ...time, fields: this.options.state?.() });
        break;
      case "entities":
        this.entities(id, command);
        break;
      case "screenshot":
        if (integer(command.max_width, 1, 2048) && integer(command.max_height, 1, 2048)) {
          this.capture = { ...request, width: command.max_width, height: command.max_height };
        } else {
          this.error(id, "invalid_argument", "invalid capture limits");
        }
        break;
      case "input":
        this.input(request, command.steps);
        break;
      case "reset":
        this.options.reset?.();
        this.ok(id, op, { frame: this.frame });
        break;
      case "seed":
        if (!integer(command.seed, 0, 0xffffffff)) {
          this.error(id, "invalid_argument", "invalid random seed");
          break;
        }
        this.options.seed?.(command.seed);
        this.ok(id, op, { frame: this.frame, seed: command.seed });
        break;
      case "metrics":
        this.ok(id, op, { ...time, samples: this.options.metrics?.() });
        break;
      case "logs": {
        const { after, limit } = command;
        if (!integer(after, 0, Number.MAX_SAFE_INTEGER) || !integer(limit, 1, 100)) {
          this.error(id, "invalid_argument", "invalid log cursor or limit");
          break;
        }
        const entries = this.logs.filter((entry) => entry.sequence > after).slice(0, limit);
        this.ok(id, op, { entries, next_after: entries.at(-1)?.sequence ?? after });
        break;
      }
      default:
        this.error(id, "unsupported_capability", "unknown command");
    }
  }

  private entities(id: string, command: RecordData): void {
    const { offset, limit, component, within, entity_id: entityId } = command;
    if (!integer(offset, 0, 100000) || !integer(limit, 1, 100)) {
      this.error(id, "invalid_argument", "invalid entity pagination");
      return;
    }
    const minimum = object(within) && isVec3(within.min) ? new Vector3(...within.min) : undefined;
    const maximum = object(within) && isVec3(within.max) ? new Vector3(...within.max) : undefined;
    const entities = (this.options.entities?.() ?? []).filter((entity) => {
      if ((typeof entityId === "string" && entity.id !== entityId) || (typeof component === "string" && !entity.components.includes(component))) {
        return false;
      }
      return !minimum || !maximum || new Box3(minimum, maximum).containsPoint(entity.object.getWorldPosition(new Vector3()));
    });
    const page = entities.slice(offset, offset + limit).map(({ id, name, object, components }) => {
      object.updateWorldMatrix(true, true);
      const position = object.getWorldPosition(new Vector3());
      const bounds = new Box3().setFromObject(object);
      if (bounds.isEmpty()) {
        bounds.set(position, position);
      }
      return {
        id, name, components, world_position: position.toArray(), world_rotation_xyzw: object.getWorldQuaternion(new Quaternion()).toArray(),
        world_bounds: { min: bounds.min.toArray(), max: bounds.max.toArray() },
      };
    });
    this.ok(id, "entities", { timestamp_ms: Date.now(), coordinate_system: "right_handed_y_up", unit: "world_unit", entities: page, next_offset: offset + page.length < entities.length ? offset + page.length : null });
  }

  private input(request: Request, value: unknown): void {
    const steps: Input["steps"] = [];
    let total = 0;
    if (Array.isArray(value) && value.length > 0 && value.length <= 32) {
      for (const step of value) {
        if (!object(step) || !action(step.action) || !integer(step.frames, 1, 120)) {
          this.error(request.id, "invalid_argument", "invalid input step");
          return;
        }
        steps.push({ action: step.action, frames: step.frames });
        total += step.frames;
      }
    }
    const first = steps[0];
    if (!first || total > 300) {
      this.error(request.id, "invalid_argument", "invalid input length");
      return;
    }
    this.currentInput = { ...request, steps, index: 0, remaining: first.frames, processed: 0 };
  }

  /** Invoke before each actual game simulation tick. Do not merge with keyboard while defined. */
  beginTick(): Action | undefined {
    if (this.currentInput && performance.now() >= this.currentInput.deadline) {
      this.error(this.currentInput.id, "timeout", "input ran out of time");
      this.currentInput = undefined;
    }
    return this.currentInput?.steps[this.currentInput.index]?.action;
  }

  /** Invoke after that same simulation tick has applied the returned action. */
  endTick(): void {
    this.frame += 1;
    const input = this.currentInput;
    if (!input) {
      return;
    }
    input.processed += 1;
    input.remaining -= 1;
    if (input.remaining === 0) {
      input.index += 1;
      const step = input.steps[input.index];
      if (step) {
        input.remaining = step.frames;
      } else {
        this.currentInput = undefined;
        this.ok(input.id, "input", { frames: input.processed, end_frame: this.frame });
      }
    }
  }

  /** Invoke immediately after renderer.render, in the same callback. */
  afterRender(): void {
    const request = this.capture;
    const source = this.options.screenshot;
    if (!request || !source) {
      return;
    }
    this.capture = undefined;
    if (performance.now() >= request.deadline) {
      this.error(request.id, "timeout", "render capture deadline elapsed");
      return;
    }
    try {
      const scale = Math.min(1, request.width / source.width, request.height / source.height);
      const canvas = document.createElement("canvas");
      canvas.width = Math.max(1, Math.floor(source.width * scale));
      canvas.height = Math.max(1, Math.floor(source.height * scale));
      const context = canvas.getContext("2d");
      if (!context || !source.width || !source.height) {
        this.error(request.id, "runtime", "rendered viewport is unavailable");
        return;
      }
      context.drawImage(source, 0, 0, canvas.width, canvas.height);
      const png = canvas.toDataURL("image/png").split(",")[1];
      if (!png || png.length > 2_796_204) {
        this.error(request.id, "runtime", "screenshot exceeds PNG limit");
        return;
      }
      this.ok(request.id, "screenshot", { timestamp_ms: Date.now(), frame: this.frame, width: canvas.width, height: canvas.height, png_base64: png });
    } catch {
      this.error(request.id, "runtime", "canvas capture failed");
    }
  }

  /** Opt-in project messages only. Never pass secrets or raw console/network data. */
  log(level: LogLevel, message: string): void {
    if (this.options.logs) {
      this.logs.push({ sequence: ++this.sequence, timestamp_ms: Date.now(), level, message: message.slice(0, 400) });
      if (this.logs.length > 100) {
        this.logs.shift();
      }
    }
  }
}
