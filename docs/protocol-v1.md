# Runtime bridge protocol v1

The runtime side uses JSON text messages on `ws://<loopback>:<port>/runtime`.
The bridge is separate from MCP and never implements MCP framing. Run
`game-runtime-mcp schema` for JSON Schema draft 2020-12. The top-level document
contains separate complete schemas for `adapter_message`, `bridge_message`,
`scenario`, and `multiplayer_scenario`.

## Session

1. Adapter opens the socket, sending its browser `Origin` if applicable.
   Native adapters use their configured project credential. For a browser,
   put the controller-issued 90-second single-use pairing code in `token`.
2. First message, within 3 seconds:

   ```json
   {"type":"register","version":1,"token":"<project runtime credential>","runtime_id":"local-123","project_id":"my-game","engine":"godot","build_id":"rev-abc","role":"game","capabilities":["state","input"]}
   ```

3. Bridge replies `{"type":"registered","version":1,"runtime_id":"local-123","capabilities":["state"]}`
   if, for example, the project is read-only. Registration returns a typed
   error and closes on authentication, unsupported version, ID conflict, or
   capacity failure. V1 requires an exact protocol match. Roles are `game`,
   `client`, `server`, and `test_player`; they are project-declared metadata.
   The first browser registration also receives `reconnect_token`. Keep
   it only in memory and use it as `token` on reconnect with the original
   identity and origin. A code cannot be replayed after successful admission.
   Reconnect tokens expire after eight hours and are never accepted from
   requests without a browser origin.
4. Adapter sends `{"type":"heartbeat"}` every 3 seconds even during input.
   The bridge closes if it has received no heartbeat for 12 seconds.
5. A transport disconnect, timeout or cancellation clears synthetic input and
   capture work. Reconnect using the same instance ID with exponential backoff,
   except for permanent registration errors. Reconnection creates a new
   connection identity; mutations are never replayed automatically.

## Commands and results

Only one command per runtime is in flight. ID is an opaque correlation string;
reuse the exact received value.

```json
{"type":"request","id":"b566e98d-f054-4c6e-b382-d1dd26325729","timeout_ms":11999,"command":{"operation":"state"}}
{"type":"response","id":"b566e98d-f054-4c6e-b382-d1dd26325729","response":{"status":"ok","data":{"kind":"state","value":{"timestamp_ms":1796200000000,"frame":140,"fields":{"health":3}}}}}
```

For an error, return `{"status":"error","error":{"code":"unsupported_capability","message":"short safe context"}}`
in the response. An operation is routed only when the server and adapter both
enabled the capability. Error messages from adapters are replaced with safe
server text before MCP exposure; the typed error code is preserved. Wrong
correlations or response kinds terminate the connection.

A `{"type":"cancel","id":"..."}` is a best-effort notification. The bridge
closes the socket after it; release synthetic state on cancellation, close,
and the local per-command deadline. A timed-out operation may already have
changed gameplay state. Never replay it without operator intent.

## Limits and observations

- Registration, idle traffic, and MCP input: 32 KiB each. Ordinary adapter
  responses: 128 KiB. Screenshot envelopes: 4 MiB; decoded PNG: at most
  2 MiB and 2048 × 2048. The WebSocket frame/message limit is always 4 MiB.
- Runtime metadata IDs: 1–64 ASCII letters, digits, hyphens or underscores.
  Entity and log pages: up to 100 records. Input: 1–32 steps, each 1–120
  simulation ticks, at most 300 ticks total.
- Command deadline is 12 seconds; socket send deadline is 2 seconds.
  One queued command per connection; excess work returns `busy`. The bridge
  allows 64 WebSocket connections and up to 128 messages/s per connection.
- `timestamp_ms` is Unix epoch time from the producer. `frame` counts game
  simulation ticks on that adapter; a viewport image shows the last draw
  associated with the reported tick, not a wall-clock synchronization promise.
- An entity's position, XYZW quaternion, and axis-aligned bounding box are in
  world coordinates. Spatial filters match the entity origin, inclusively.
  Three.js uses right-handed Y-up world units. The Godot 2D demo uses X right,
  Y down, and Z zero. Always read `coordinate_system` and `unit`.
- Metrics carry a `unit` and `source` (`measured` or `estimate`). Missing
  samples are unsupported/unavailable, never implicit zero. JavaScript-facing
  counters should remain within the safe 53-bit integer range.

V1 snapshots, logs, and metrics are request/response. Push events,
subscriptions, binary/chunked artifact transfer, and video are not part of
the current wire contract.
