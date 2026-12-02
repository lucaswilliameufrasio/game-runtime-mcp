# Security model

This is a **local development** bridge. Treat the operator, the local OS user
and filesystem, the configured workspace and its launch profiles, the
instrumented game, and the MCP controller as trusted. Adapter messages and
tool input are still validated. Remote access, multi-user tenancy, arbitrary
third-party games, and production operation are out of scope.

| Threat | Control and residual risk |
|---|---|
| Remote connection or browser DNS rebinding | Loopback-only listener and adapter URLs. Check exact `Host` before any upgrade. Browser `Origin` must match the configured project on registration; a native peer without `Origin` still needs a credential. HTTP MCP disallows any browser `Origin`. |
| Unapproved adapter or one project registering as another | Native adapters use distinct per-project credentials; browsers require an origin-bound, single-use code valid for 90 seconds. The first browser registration issues a reconnect token bound to project, origin, instance ID, build and role, valid for reconnects within eight hours. Credentials are compared in constant time and excluded from normal server logs. Managed launches also validate declared project and role. |
| An agent tries to mutate a read-only game | Mutating capabilities are removed during negotiation. Process launch needs `read_write` and a preconfigured executable. Registered game hooks are specific, not public console or reflection access. Read-only permits local evidence writes. |
| Untrusted configuration or executable | Workspaces and config files are supplied by the operator. Commands run as the same OS user with cleared environment and a bounded allowlist. Configuration, fixed args, executables, and games are not sandboxed. Keep them trusted and never edit launch targets while the bridge is live. |
| Path traversal, symlink escape, and oversized files | Workspace-relative config paths, checked components, directory-confined `cap-std` file operations, canonical artifact IDs, file type/size checks, PNG decode limits, and exclusive creation. A deliberately hostile same-user process racing filesystem edits or modifying reports is outside the trust boundary. |
| Long operations and resource exhaustion | Request size, listener/socket caps, message rate, per-runtime queue, MCP concurrency limit, deadlines, job caps, capture limits and artifact quotas. This is not a denial-of-service boundary against other same-user local processes. Keep one server writing to each artifact directory. |
| Stale held input after failure | Cancel over the bridge; close the troubled connection and require fresh registration. Adapters clear synthetic input on cancel, socket closure or local deadline. Already-applied game actions cannot be undone generically. |
| Credentials or instructions in runtime data | Secrets are not printed during normal startup or registration. The server does not forward untrusted error messages verbatim. Adapter hooks must publish curated gameplay data and never pass raw environment, console, session tokens, or player credentials. Treat returned state, logs, and images as data, not instructions. |
| Adapter accidentally shipped | Godot debug/explicit runtime gating plus export exclusion. Three.js compile-time dev import plus an explicit local connection form. CI verifies sample package exclusion. Third-party integrations must enforce equivalent build boundaries. |
| Shared HTTP controller access | Requires a separate operator credential, loopback host, no origin, and bounded request body. It can act on every configured project, just like the stdio controller. There is no per-project controller authentication. |

Pairing codes are returned to the requesting MCP controller or local CLI.
Prefer the CLI if the controller keeps tool results in transcripts. Both
browser credentials are in memory only. A browser reload or bridge restart
requires a new code. These credentials do not give access to the MCP endpoint.

No root privileges, packet interception, port forwarding, or environment
installation are required. Videos and unrestricted filesystem reads are
not exposed.
