# MCP tool catalog and capability matrix

`game-runtime-mcp schema --tools` is the current typed tool catalog. The
same schemas are returned by MCP `tools/list`. Use `game_get_capabilities`
for each concrete instance; the adapter and project configuration must
both enable its operations. Calls to a known tool with a missing runtime
capability return `unsupported_capability`. Tools with no implementation
are absent from discovery.

## Implemented tools

| Group | Tool names | Scope |
|---|---|---|
| Runtime | `game_list_instances`, `game_get_capabilities`, `game_get_runtime_info`, `game_wait_until_ready` | Connected local instances. |
| Runtime | `game_create_browser_pairing` | Origin-bound, single-use browser pairing codes. |
| Runtime | `game_launch`, `game_stop`, `game_restart`, `game_reset` | Configured direct child process or advertised reset hook. |
| World | `game_get_state`, `game_list_entities`, `game_inspect_entity` | Curated state and tracked entities, with field selection, paging, component and origin-box filters. |
| Visual | `game_capture_screenshot` | Actual active Godot viewport or supplied browser canvas (Canvas 2D or WebGL); maximum dimensions, native PNG, artifact UUID. |
| Gameplay | `game_send_input`, `game_wait_for_condition` | Bounded frame-based semantic actions and scalar waits. |
| Development | `game_set_random_seed` | Explicitly enabled, typed game RNG hook. |
| Observability | `game_get_metrics`, `game_get_logs`, `game_get_errors` | Opt-in engine and game data. Errors filter the log page; no engine-wide log interception. |
| Profiles | `game_start_profile`, `game_stop_profile`, `game_get_profile_summary` | Bounded sampling of advertised metrics, with min/p50/p95/p99/max, counts and provenance. |
| Automated QA | `game_run_scenario`, `game_run_assertions`, `game_replay_scenario`, `game_compare_screenshots`, `game_generate_test_report`, `game_get_job`, `game_cancel_job` | Versioned JSON scenario replay, local reports, artifacts and decoded pixel comparison. |
| Multiplayer QA | `game_spawn_test_client`, `game_disconnect_test_client`, `game_run_multiplayer_scenario`, `game_get_multiplayer_report` | Opted-in same-project test process lifecycle and barrier-based command rounds. |

MCP resources: `game://runtimes`, `game://artifacts/{project}`,
`game://artifacts/{project}/{artifact}` for stored PNGs,
`game://scenarios/{project}`, `game://scenarios/{project}/{scenario}`,
and `game://reports/{project}/{report}`. Artifacts are project-local.

## Adapter coverage

| Capability | Godot 4 | Three.js |
|---|---|---|
| Discovery, heartbeat, reconnect, auth | Implemented | Implemented |
| Project-supplied state and tracked entities | Implemented | Implemented |
| Real screenshot | Implemented with desktop rendering | Implemented for supplied canvas after render |
| Semantic frame input, reset and RNG seed | Implemented when opted in | Implemented when opted in |
| Project log ring and error filtering | Implemented | Implemented |
| Metrics in demo | FPS, active entities, rendered draw calls | Renderer draws/triangles, rAF interval/FPS |
| Statistical sampling | Implemented over available metrics | Implemented over available metrics |
| Scenario replay | Implemented; fixed tick demo | Implemented; fixed tick demo |
| Managed test client | Verified with a separate Godot process | External browser runtime discovery works; managed browser launching is unverified |
| Multiplayer orchestration | Partial; command barriers, no game networking in demo | Partial; shared orchestration, no networked demo |
| Production adapter exclusion | Verified from export pack | Verified from production JavaScript |
| Bevy, Unity, Unreal Engine, PlayCanvas, Phaser | Extension guidance only | Extension guidance only |

## Remaining specification scope

- **World:** general scene graph, player, camera, environment, objectives,
  navigation, raycast and collision tools. Games may publish selected fields
  via their state hook today.
- **Visual:** capture video or a selected camera/viewport; material, lighting,
  animation and render pipeline inspection; large/binary/chunked transfers.
- **Input/development:** raw physical keys and pointer, explicit pause/resume
  or stepping global frames, typed spawn/remove/teleport and other state
  controls, timescale or debug overlays.
- **Observability:** engine trace profiling, memory/CPU/GPU timings and network
  statistics. Metric polling does not imply frame-by-frame instrumentation.
- **Multiplayer:** match/player APIs, distinct simulated bots, isolated
  connection latency/jitter/loss or network-level disconnection. Managed
  `test_player` processes and synchronized test commands are available.
- **Replay/transport:** input recording, engine-complete deterministic
  recordings, push events, and subscriptions.
