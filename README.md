# Game Runtime MCP

Inspect, control, and test your own running development games through Model
Context Protocol. One local Rust process can serve several independent projects
and game instances at once. The server uses the official MCP SDK and does not
link to any game engine.

Game Runtime MCP includes a Godot GDScript addon, a Three.js TypeScript adapter,
and two versions of the playable **Signal Vault** demo. Discover the game, read
its current state, capture a real PNG, drive the player, replay a saved
scenario, and compare screenshots through the same connection.

**Works without a model provider or API key.** Use a compatible MCP client
over stdio or authenticated loopback Streamable HTTP. The client chooses the
model, if any. See [client compatibility](docs/clients.md).

| Godot 4 | Three.js |
|---|---|
| ![Signal Vault in Godot with the exit activated and health at two](docs/images/signal-vault-godot.png) | ![Signal Vault in Three.js with the player standing on the exit platform](docs/images/signal-vault-three.png) |

Both images were captured from running demos by the scenario runner.

## Install from source

With [Git](https://git-scm.com/) and [rustup](https://rustup.rs/) installed:

```sh
git clone https://github.com/lucaswilliameufrasio/game-runtime-mcp.git
cd game-runtime-mcp
rustup toolchain install 1.100.1 --profile minimal
cargo +1.100.1 install --locked --path runtime-cli
game-runtime-mcp version
```

Ensure Cargo's bin directory is on your `PATH`, or use the executable's
absolute path in your MCP client. When available, installers and native
archives will appear under [GitHub Releases](https://github.com/lucaswilliameufrasio/game-runtime-mcp/releases).

## Quick start: playtest the Three.js demo from the terminal

This path uses the MCP CLI as the client and requires no AI agent. In a
terminal with Node 24 and `openssl`, generate two distinct tokens and start
the bridge from the repository root:

```sh
export THREE_VAULT_TOKEN="$(openssl rand -hex 32)"
export GAME_RUNTIME_MCP_HTTP_TOKEN="$(openssl rand -hex 32)"
game-runtime-mcp serve --http --config examples/three/game-runtime.toml
```

In a second terminal, start the game:

```sh
npm --prefix examples/three ci
npm --prefix examples/three run dev
```

Open <http://127.0.0.1:5173>. In a third terminal, set
`GAME_RUNTIME_MCP_HTTP_TOKEN` to the same value without saving it to the
repository. Generate a code:

```sh
game-runtime-mcp pair three-vault http://127.0.0.1:5173
```

Paste the returned `code` in the pairing form within 90 seconds. Then copy
the runtime ID displayed by the game and substitute it for `YOUR_RUNTIME_ID`:

```sh
game-runtime-mcp list
game-runtime-mcp test YOUR_RUNTIME_ID objective
```

Keep the demo tab active during the test. The job prints a terminal status
and writes the report and screenshots into `examples/three/.runtime-artifacts/`.
Use the [stdio setup below](#connect-both-games-to-one-server) to connect a
coding agent instead.

## Play the demos

Both games use **WASD or arrows**, **E** to interact, and **R** to restart. Pick
up the cyan relay and use the green exit. The red sentinel damages you if you
take the direct route.

- **Three.js:** with Node 24 LTS, run `npm ci` and `npm run dev` in
  `examples/three`, then open <http://127.0.0.1:5173>. The local pairing form is
  only present in the development build.
- **Godot:** open `examples/godot/project.godot` in Godot 4 and run the main
  scene. To use MCP, copy the owned `adapters/godot/addons/game_runtime/`
   directory into `examples/godot/addons/`, then start the debug game with the
  environment shown below. The game also works without the addon.

## Connect both games to one server

Set distinct random runtime credentials in the environment that launches the
MCP server. Example for Bash or Zsh, from the repository root:

```sh
export GODOT_VAULT_TOKEN="$(openssl rand -hex 32)"
export THREE_VAULT_TOKEN="$(openssl rand -hex 32)"
```

Fish: `set -gx GODOT_VAULT_TOKEN (openssl rand -hex 32)` (repeat for
`THREE_VAULT_TOKEN`). PowerShell 7: `$env:GODOT_VAULT_TOKEN =
[Convert]::ToHexString([System.Security.Cryptography.RandomNumberGenerator]::GetBytes(32))`
(repeat for `THREE_VAULT_TOKEN`).

Stop any HTTP demo server on the default port first. Configure your stdio MCP
client to start the server. Example for clients that
use the `mcpServers` JSON format:

```json
{
  "mcpServers": {
    "game-runtime": {
      "command": "/absolute/path/to/game-runtime-mcp",
      "args": [
        "serve",
        "--config", "/absolute/path/to/game-runtime-mcp/examples/godot/game-runtime.toml",
        "--config", "/absolute/path/to/game-runtime-mcp/examples/three/game-runtime.toml"
      ]
    }
  }
}
```

Supply the project credentials through your client's environment or secret
settings. Do not commit them in client configuration. The bridge defaults to
`ws://127.0.0.1:38041/runtime`. For Three.js, request a one-time code by calling
`game_create_browser_pairing` with
`{"project_id":"three-vault","origin":"http://127.0.0.1:5173"}`. Paste the
returned bridge URL and code in the development form within 90 seconds.
The browser never needs either project credential. To connect the Godot demo:

```sh
GAME_RUNTIME_DEV=1 GAME_RUNTIME_INSTANCE=godot-demo \
GAME_RUNTIME_URL=ws://127.0.0.1:38041/runtime \
GAME_RUNTIME_TOKEN="$GODOT_VAULT_TOKEN" godot --path examples/godot
```

In PowerShell, set those variables with `$env:NAME = 'value'` before running
`godot --path examples/godot`. The desktop runs have live viewport capture;
Godot deliberately omits it in headless mode.

### Run a QA scenario

1. Call `game_list_instances`, then `game_get_capabilities` with a returned
   `runtime_id`.
2. Use `game_get_state`, `game_list_entities`, and `game_capture_screenshot`
   to inspect what is running. The screenshot result contains a native MCP image.
3. Call `game_run_scenario` with `{"runtime_id":"godot-demo","scenario_id":"objective"}`.
   Poll `game_get_job` with its `job_id` for the terminal result.
4. Read the report with `game_generate_test_report`; its step evidence records
   the exact input, observed assertions, metrics, and screenshot artifact IDs.
   Read an image later through `game://artifacts/{project}/{artifact}`.
5. After changing the game and reloading it, call `game_replay_scenario` with
   the old report ID. Compare two images using `game_compare_screenshots`.

Artifact manifests and scenario files are also exposed as MCP resources.
The report records the build ID supplied by the adapter; update that ID when
testing a different build. The demos use fixed fixture identifiers.

### Use the CLI against an existing server

The `list`, `pair`, `launch`, and `test` subcommands connect via Streamable HTTP rather
than starting their own registry. Use a separate random
`GAME_RUNTIME_MCP_HTTP_TOKEN` for the local HTTP server and CLI:

```sh
export GAME_RUNTIME_MCP_HTTP_TOKEN="$(openssl rand -hex 32)"
game-runtime-mcp serve --http --config examples/godot/game-runtime.toml
# From another shell with the same HTTP credential:
game-runtime-mcp list
game-runtime-mcp test godot-demo objective
```

If the HTTP server also loads the Three.js config, obtain a code with
`game-runtime-mcp pair three-vault http://127.0.0.1:5173` and paste it
directly into the game.

`--http` serves MCP at `http://127.0.0.1:38041/mcp` with an
`Authorization: Bearer …` header. The game still connects via `/runtime` with
its own credential. Do not start stdio and HTTP servers on the same port.

## Instrument another game

Run `game-runtime-mcp init` in a trusted project directory to write a disabled
configuration template. Enable development explicitly, select allowed
capabilities, and integrate the appropriate adapter. `doctor` validates the
setup without launching the game. You can add multiple `--config` arguments.
See the [adapter guide](docs/adapters.md) and [configuration reference](docs/configuration.md).

## Status and reference

Early development: Godot and Three.js demo workflows are verified on Linux.
Multiplayer support coordinates local test processes and scenario rounds;
it does not emulate network conditions. See the capability matrix for other
limits.

- [Architecture](docs/architecture.md)
- [Runtime protocol v1](docs/protocol-v1.md)
- [Security model](docs/security.md)
- [MCP tool catalog and capability matrix](docs/capabilities.md)
- [Scenario and replay format](docs/scenarios.md)
- [Implementation and verification report](docs/implementation-report.md)
- [Releases and distribution](docs/releasing.md)
- [Contributing](CONTRIBUTING.md) · [MIT license](LICENSE)
