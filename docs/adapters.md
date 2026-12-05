# Build an engine adapter

Use the versioned [runtime protocol](protocol-v1.md) and generate schemas with
`game-runtime-mcp schema`. Integrations can use any WebSocket client and
engine version that meets the documented wire contract. There is no server-side
engine plugin API or dependency.

## Godot 4

Copy `adapters/godot/addons/game_runtime` into your project only for local
development. In a debug build with an explicit project opt-in environment
flag, dynamically load `res://addons/game_runtime/runtime_adapter.gd`,
construct a node, and call `configure(options)` before adding it to the
scene tree. Exclude `addons/game_runtime/*` from **every** release preset; do
not preload it, register it as an unconditional autoload, or depend on a
release build check to remove packaged files.

`options` accepts `url`, `token`, `project_id`, `build_id`, `runtime_id`,
`role`, `development`, optional `viewport`, and a `hooks` dictionary.
`state`, `entities`, `metrics`, `reset`, and `seed` are explicitly provided callables.
Enable `input` and `logs` with boolean flags. In `_physics_process`, use
`adapter.begin_tick()` when enabled, fall back to normal gameplay input if it
returns an empty string, then call `adapter.end_tick()` after simulating the
tick. Screenshots use `RenderingServer.frame_post_draw` and are unavailable
with the headless display driver. `log_event` accepts explicitly curated
info/warn/error messages. See the [Godot demo](../examples/godot/vault.gd).

## Three.js

Install `adapters/three` as a local dev dependency; it exports TypeScript
source and has a Three.js peer dependency. In Vite, dynamically import the
development entry in an `if (import.meta.env.DEV)` branch. Other bundlers must
provide an equivalent compile-time gate. Runtime `development: true` alone
does not remove bundled code. Pass hooks to `new GameRuntimeAdapter(options)`.
Only the hooks provided by the game are advertised.

In the normal main-thread simulation callback:

```ts
const action = adapter?.beginTick() ?? readPlayerControls();
simulateFixedTick(action);
adapter?.endTick();
renderer.render(scene, camera);
adapter?.afterRender();
```

Render capture copies the actual supplied canvas immediately after draw,
before its backbuffer can be invalidated. DOM overlays are not included in
the PNG. `entities` returns an explicit list of `TrackedEntity` references;
the adapter resolves world transforms and bounds using Three.js. It does not
traverse arbitrary internal state. Pass a controller-issued one-time code
as `pairingCode`. Never inject a credential with `VITE_*` variables in an
HTML/JavaScript bundle. Call `dispose`
when the integration is torn down. See the
[Three.js demo](../examples/three/src/main.ts).

When project-local stdio servers can run concurrently, launch each with
`serve --bind 127.0.0.1:0`. Pass the returned pairing `bridge_url` to the
development form together with the code so each tab attaches to the right
server regardless of assigned port.

For a Canvas 2D game, use the same adapter with `engine: "canvas2d"`
and set `engine = "canvas2d"` in the project TOML. Leave `entities` unset
unless supplying Three.js objects. The adapter still imports Three.js;
the development-only import keeps it out of a Canvas 2D release.
Use browser automation for normal controls and the full page with its HUD.

The optional [browser smoke runner](../adapters/three/test-tools/browser-smoke.mjs)
can be copied alongside the adapter into a game using Vite and Playwright.
It exercises the game's `tools/game-runtime/start.py` stdio launcher and
development pairing form. This smoke is for read-only integrations that
advertise exactly `state`, `screenshot`, and `metrics`. The caller supplies
the allowed Vite port, engine name, expected metrics, and player journey.
The runner checks for state changes through real input, a bounded,
non-blank PNG, and a panel that shows `Disconnected` after `pagehide`.
Keep it separate from the packaged game QA.

## Other engines

The extension boundary is the same registration, dispatch and snapshot schema:

| Engine | Suggested hook boundary |
|---|---|
| Bevy | Network worker hands bounded commands to a fixed-update ECS system; publish explicitly selected query results. |
| Unity | Marshal pending commands into `FixedUpdate` or an owned player-loop phase; capture the requested camera/render target after rendering. |
| Unreal Engine | Dispatch from WebSocket callbacks to the game thread; use the viewport readback path and named actor interfaces. |
| PlayCanvas | Dispatch from the application update loop and capture the actual graphics-device canvas after draw. |
| Phaser | Dispatch semantic actions on scene update and capture the current renderer surface. |

These five adapters are interface guidance only. To implement one, start with
state and heartbeat, then add one typed capability at a time. Test cancellation
and bounded failures with a real local game, and inspect its release bundle
or export to confirm exclusion.
