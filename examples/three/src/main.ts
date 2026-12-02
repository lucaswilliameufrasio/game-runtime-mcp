import * as THREE from "three";
import type { Action, GameRuntimeAdapter, TrackedEntity } from "@game-runtime/three";

const viewport = document.querySelector("#viewport");
const hud = document.querySelector("#hud");
if (!viewport || !hud) {
  throw new Error("Demo layout is missing");
}

const renderer = new THREE.WebGLRenderer({ antialias: true });
renderer.setSize(960, 540, false);
renderer.domElement.setAttribute("aria-label", "Signal Vault game viewport");
viewport.append(renderer.domElement);
const scene = new THREE.Scene();
scene.background = new THREE.Color("#141e33");
const camera = new THREE.OrthographicCamera(-8.8, 8.8, 4.95, -4.95, 0.1, 80);
camera.position.set(8.5, 10, 12);
camera.lookAt(5.2, 0, 0);
scene.add(new THREE.HemisphereLight("#caf6ff", "#47527b", 2.1));
const sun = new THREE.DirectionalLight("#fff1c6", 2.8);
sun.position.set(-4, 7, 6);
scene.add(sun);

function box(w: number, h: number, d: number, color: string, x: number, y: number, z: number): THREE.Mesh {
  const mesh = new THREE.Mesh(new THREE.BoxGeometry(w, h, d), new THREE.MeshStandardMaterial({ color, roughness: 0.75 }));
  mesh.position.set(x, y, z);
  scene.add(mesh);
  return mesh;
}

box(14, 0.28, 6, "#324365", 5.5, -0.15, 0);
for (let tile = -1; tile <= 12; tile += 1) {
  box(0.92, 0.03, 0.07, "#657ca1", tile, 0.005, 0);
  box(0.93, 0.16, 0.14, "#4cb2ad", tile, 0.02, -2.92);
  box(0.93, 0.16, 0.14, "#526799", tile, 0.02, 2.92);
}
const player = box(0.62, 0.9, 0.62, "#ffe2a1", 0, 0.45, 0);
const relay = box(0.55, 0.55, 0.55, "#43e0eb", 3, 0.65, 0);
relay.rotation.y = Math.PI / 4;
const sentinel = box(0.84, 1.15, 0.84, "#dc414f", 6, 0.575, 0);
box(1.7, 0.04, 1.7, "#83303d", 6, 0.018, 0);
const exit = box(0.9, 0.18, 0.9, "#8deb8f", 10, 0.09, 0);
box(1.8, 0.06, 1.8, "#356f5d", 10, 0.02, 0);

let runtime: GameRuntimeAdapter | undefined;
let health = 3;
let collected = false;
let completed = false;
let hit = false;
let seed = 0;
let rafInterval = 0;
let rafSamples = 0;
let previous = 0;
let accumulator = 0;
const tickMs = 1000 / 60;
const held = new Set<string>();
const keys: Record<string, Action> = { KeyA: "left", ArrowLeft: "left", KeyD: "right", ArrowRight: "right", KeyW: "up", ArrowUp: "up", KeyS: "down", ArrowDown: "down", KeyE: "interact" };

function reset(): void {
  player.position.set(0, 0.45, 0);
  relay.visible = true;
  sentinel.visible = true;
  health = 3;
  collected = false;
  completed = false;
  hit = false;
  setSeed(0);
  held.clear();
  runtime?.log("info", "Vault reset");
}

function setSeed(value: number): void {
  seed = value;
  const sample = (Math.imul(seed, 1664525) + 1013904223) >>> 0;
  relay.rotation.y = Math.PI * sample / 0x1_0000_0000;
}

window.addEventListener("keydown", (event) => {
  if (!keys[event.code] && event.code !== "KeyR") {
    return;
  }
  if (event.target instanceof HTMLInputElement || event.target instanceof HTMLButtonElement) {
    return;
  }
  event.preventDefault();
  if (event.code === "KeyR") {
    reset();
  } else {
    held.add(event.code);
  }
});
window.addEventListener("keyup", (event) => held.delete(event.code));
window.addEventListener("blur", () => held.clear());

function tick(action: Action): void {
  if (completed) {
    return;
  }
  const p = player.position;
  if (action === "left" || action === "right") {
    p.x = THREE.MathUtils.clamp(p.x + (action === "right" ? 0.125 : -0.125), -1, 12);
  }
  if (action === "up" || action === "down") {
    p.z = THREE.MathUtils.clamp(p.z + (action === "down" ? 0.125 : -0.125), -2.5, 2.5);
  }
  if (!hit && horizontalDistance(sentinel) < 0.8) {
    hit = true;
    health -= 1;
    sentinel.visible = false;
    runtime?.log("warn", "Sentinel hit the player");
  }
  if (action === "interact" && !collected && horizontalDistance(relay) < 0.8) {
    collected = true;
    relay.visible = false;
    runtime?.log("info", "Relay recovered");
  }
  if (action === "interact" && collected && horizontalDistance(exit) < 0.8) {
    completed = true;
    runtime?.log("info", "Vault exit activated");
  }
}

function horizontalDistance(object: THREE.Object3D): number {
  return Math.hypot(object.position.x - player.position.x, object.position.z - player.position.z);
}

function localAction(): Action {
  for (const code of held) {
    const action = keys[code];
    if (action) {
      return action;
    }
  }
  return "idle";
}

const tracked: TrackedEntity[] = [
  { id: "player", name: "Courier", object: player, components: ["player"] },
  { id: "relay", name: "Relay", object: relay, components: ["interactable"] },
  { id: "sentinel", name: "Sentinel", object: sentinel, components: ["enemy"] },
  { id: "exit", name: "Exit", object: exit, components: ["interactable"] },
];

renderer.setAnimationLoop((now) => {
  if (previous !== 0) {
    const delta = now - previous;
    accumulator += Math.min(delta, 100);
    if (runtime) {
      rafInterval = delta;
      rafSamples += 1;
    }
  }
  previous = now;
  while (accumulator >= tickMs) {
    const action = runtime?.beginTick() ?? localAction();
    tick(action);
    runtime?.endTick();
    accumulator -= tickMs;
  }
  const status = `Health ${health}/3 · ${completed ? "EXIT ACTIVATED" : collected ? "Relay secured · activate the exit" : "Recover the relay"}`;
  if (hud.textContent !== status) {
    hud.textContent = status;
  }
  renderer.render(scene, camera);
  runtime?.afterRender();
});

if (import.meta.env.DEV) {
  void import("./development").then(({ install }) => install({
    development: true,
    projectId: "three-vault",
    buildId: "three-demo-v1",
    state: () => ({ health, collected, completed, player_x: player.position.x, player_z: player.position.z, seed }),
    entities: () => tracked.filter(({ object }) => object.visible),
    screenshot: renderer.domElement,
    input: true,
    reset,
    seed: setSeed,
    metrics: () => {
      const metrics: Record<string, { value: number; unit: string; source: "measured" }> = {
        draw_calls: { value: renderer.info.render.calls, unit: "calls", source: "measured" },
        triangles: { value: renderer.info.render.triangles, unit: "triangles", source: "measured" },
      };
      if (rafSamples > 0 && rafInterval > 0) {
        metrics.frame_interval = { value: rafInterval, unit: "ms", source: "measured" };
        metrics.fps = { value: 1000 / rafInterval, unit: "frames/s", source: "measured" };
      }
      return metrics;
    },
    logs: true,
  }, (adapter) => {
    runtime = adapter;
  })).catch(() => {
    const panel = document.querySelector("#development");
    if (panel) {
      panel.textContent = "Development controls failed to load.";
    }
  });
}
