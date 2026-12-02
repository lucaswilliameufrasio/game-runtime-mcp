# Project configuration

`game-runtime-mcp init [path]` writes a disabled TOML template exclusively;
existing files are left alone. `doctor --config <file>` validates syntax,
paths, active development mode, credentials, and profile configuration. A
configuration file's directory is the project workspace. Supply one
`--config` per project to `serve`. Use a different token and unique project
ID for each config. `--bind` belongs to the process and accepts loopback
addresses only. Port `0` selects a temporary port printed on stderr.

| Key | Purpose |
|---|---|
| `development` | Required; must be explicitly `true` to serve. |
| `project_id`, `engine` | Stable project and adapter identifiers. The engine must match adapter registration. |
| `token_env` | Environment variable containing a distinct random runtime credential (32–128 printable non-space ASCII characters). |
| `access` | `read_only` (default) or `read_write`. |
| `capabilities` | Explicit per-command allowlist: `state`, `entities`, `screenshot`, `input`, `reset`, `metrics`, `logs`, `seed`. Mutations also require read-write. |
| `origins` | Exact browser origins allowed to pair, such as `http://127.0.0.1:5173`. Loopback HTTP origins with an explicit port only; empty by default. |
| `max_instances` | 1–32 (default 4) per project, independently applied to live runtime connections and managed children. |
| `artifacts` | Workspace-relative dedicated artifact directory; default `.runtime-artifacts`. Created only when writing. |
| `artifact_max_files` | Entry quota, 1–256 (default 256). Full directories reject new evidence. |
| `artifact_retention_days` | Optional TTL, 1–3650 days. Before an artifact write, prune expired regular UUID-named PNG/JSON files by modification time. Omit for manual retention. Keep the directory dedicated to MCP output. |
| `scenarios` | Workspace-relative path for named `.json` scenarios; default `scenarios`. Must not overlap `artifacts`. |
| `performance_budgets` | Map metric names to maximum numeric values in the adapter-reported unit. |
| `profiles` | Optional fixed workspace commands for locally managed children. |
| `multiplayer` | Explicit opt-in for same-project multiplayer QA plans and managed profiles marked `test_player`. Default `false`. |

Example launch profiles in an explicitly trusted workspace that already has
the executable installed:

```toml
[profiles.test_server]
executable = "local-tools/test-server"
cwd = "."
args = ["--local-test"]
role = "server"

[profiles.visitor]
executable = "local-tools/test-game"
cwd = "."
args = ["--join-local-test"]
role = "test_player"
```

Use an `.exe` file on Windows. Supported roles are `game` (default),
`client`, `server`, and `test_player`. Relative `executable` and `cwd` paths
are validated at load and checked again before spawn. Arguments are fixed
values from this file; the agent supplies only a profile name. A profile is
trusted executable authority: do not add downloaded exercises or wrappers
you have not reviewed. The server does not parse paths inside fixed trusted
arguments or restrict the OS privileges of the spawned application.

The child receives `GAME_RUNTIME_DEV=1`, `GAME_RUNTIME_TOKEN`,
`GAME_RUNTIME_INSTANCE`, `GAME_RUNTIME_PROJECT`, `GAME_RUNTIME_ROLE`, and
`GAME_RUNTIME_URL`, plus a small allowlist for the home, graphical session,
temp directory, and operating system. An adapter should use
`GAME_RUNTIME_INSTANCE` as its runtime ID to support `game_wait_until_ready`
after launch. Child standard streams are detached from MCP; use the game's
opt-in adapter log hook for inspection.
