# Architecture

```text
coding agent / CLI
    │ MCP stdio or loopback Streamable HTTP
runtime-mcp ── scenario jobs, profiles, resources, artifacts
    │ typed lease + deadline
runtime-core ── trusted config, registry, direct child processes
    │ bounded queue per registered connection
runtime-bridge ── Axum WebSocket, authentication, correlation, liveness
    │ runtime-protocol v1
game adapter ── main-thread hooks, game simulation, actual viewport
```

`runtime-protocol` is the shared Rust contract and schema source. `runtime-core`
has no MCP or engine dependency. `runtime-bridge` authenticates adapters and
delivers only the next request for a connection. `runtime-mcp` wires typed
tools through rmcp and owns playtest jobs and project artifacts. `runtime-cli`
assembles the registry and transports and exposes human setup and diagnostic
commands. Adapters and demo code live outside the Cargo workspace.

The runtime ID selects a globally unique, currently connected instance.
`project_id` selects policy and filesystem roots; `engine`, `build_id`, and
`role` are registration metadata. Each re-registration receives a distinct
`connection_id`. A disconnect removes the active registration; retained
reports still carry prior identities. Calls in flight are never retried by
the bridge. An agent must rediscover or wait before retrying and recheck state
after an interrupted mutation.

A short-lived runtime lease serializes commands across the MCP session and
jobs. A playtest holds its lease until evidence and reset actions finish.
Multiplayer jobs reserve every participant before starting; a round releases
the next round only after all its steps complete. Profile sampling skips busy
runtimes and records misses. There is no global game lock.

The MCP endpoint is a controller, and the WebSocket is an adapter endpoint.
Each role has different credentials. A bridge process launches only fixed
profiles from trusted configuration. Read-only projects can still produce
local screenshots and reports; gameplay mutation and process launch require
read-write mode. Project artifacts use UUID filenames in separated directories.

The registry, job status, and profiling summaries are in-process and
bounded. Only images and QA reports persist. Restarting the MCP server clears
active registrations and jobs; surviving external applications re-register.
Managed process stop/restart is scoped to the directly launched child.
