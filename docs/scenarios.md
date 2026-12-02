# Scenarios and replay

A single-runtime scenario is a named JSON document in the project's configured
`scenarios` directory. Names use ASCII letters, digits, hyphens, and
underscores. The server reads only `<name>.json`. It does not execute scripts
or accept code as expressions.

```json
{
  "version": 1,
  "seed": 1234,
  "reset_before": true,
  "reset_after": true,
  "capture_on_failure": true,
  "steps": [
    {"kind":"input","sequence":[{"action":"right","frames":24},{"action":"interact","frames":1}]},
    {"kind":"assert","condition":{"field":"collected","equals":true}},
    {"kind":"wait","condition":{"field":"completed","equals":false},"timeout_ms":1000},
    {"kind":"performance_budget","metric":"draw_calls","max":100},
    {"kind":"screenshot","max_width":640,"max_height":360}
  ]
}
```

- `input`: `left`, `right`, `up`, `down`, `interact`, or `idle`. Each step
  consumes actual simulation ticks. Within the sequence, synthetic input
  temporarily takes priority over local movement. Do not interact manually
  while an automated run is in progress.
- `assert`: scalar JSON equality on a named top-level field. Missing and
  explicit `null` are distinguished in the pass condition.
- `wait`: polls a bounded scalar condition at roughly 100 ms intervals; its
  deadline is 1–10000 ms.
- `performance_budget`: upper bound for a published metric. Omit `max` to use
  the project's configured bound. Missing metrics produce an unsupported
  error; measured versus estimated is retained.
- `screenshot`: capture within the given dimension caps without upscaling.
  The output is persisted PNG metadata; reports reference the image by UUID.
- `seed`: optional unsigned 32-bit value applied after reset through the
  negotiated RNG hook. Each game owns which randomness it controls.

Run with `game_run_scenario` or the HTTP CLI `test` command. The server checks
all mandatory capabilities before applying inputs. Scenarios have 1–32 steps
and at most eight explicit screenshots. Execution is bounded to 90 seconds,
followed by bounded evidence and reset cleanup. Cancel with `game_cancel_job`;
the report includes completed steps and any final error. After interruption
or loss of the connection, the server skips cleanup that requires a live
runtime. Reconnect and reset explicitly if needed.

Replay re-executes the exact stored single-runtime scenario using the target
runtime's current build and renderer. Both demos use fixed 60 Hz simulation
steps, fixed initial conditions, and a seeded visual detail. The reference scenario
replicates gameplay results on replay when there is no external input. Frame
numbers, wall clock, profiling measurements, driver output, and cross-machine
pixel identity are not replay guarantees. There is no general engine recording
or lockstep simulation capture. In the Three.js demo, inactive
browser tabs may throttle animation enough for a scenario to time out.

## Coordinating local multiplayer test runtimes

Set `multiplayer = true` and register 2–4 distinct real processes/tabs with
the same `project_id` and roles `client`, `server`, or `test_player`. A
version-1 multiplayer plan uses `rounds` instead of `steps`. Each round maps
a participant label to one supported scenario step. Call
`game_run_multiplayer_scenario` with `project_id`, `scenario_id`, and e.g.
`{"courier":"client-id","visitor":"test-id"}` as `participants`. The launcher
can spawn independently configured local test clients; it does not inject
bots or open arbitrary network connections.

Each round starts its steps concurrently and waits for all of them before
the next round. This is a command barrier, not synchronized game clocks or
packet emulation. A plan has 1–12 rounds. Read the report with
`game_get_multiplayer_report`. The
[two-couriers fixture](../examples/godot/scenarios/two-couriers.json) proves
isolation and ordering with two real Godot processes; the demo game itself is
single-player. A networked game can publish match fields via its own `state`
hook and use barriers to coordinate those assertions.
