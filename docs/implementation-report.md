# Implementation and verification report

**Snapshot:** local 0.1.0 source, 2026-12-02. Verification ran on Linux x86-64.
The checks below were run locally. See GitHub Actions for hosted results.

## Milestones

| Milestone | Delivered and verified | Remaining scope |
|---|---|---|
| 1 · Functional core | Engine-independent Rust workspace; MCP stdio; authenticated multi-project registration with live Godot and Three.js; state, tracked entities, native PNG capture, semantic input, logs, metrics, and managed launch lifecycle. | Raw physical input and advanced inspection were not implemented. |
| 2 · Automated QA | Versioned, cancellable scenarios, seeded setup, assertions, waits, budgets, before/after images, failure artifacts, exact scenario replay, JSON reports, pixel comparison, and sampled metric profiles. | Continuous input recording, full engine profiling, and blanket determinism guarantees were not implemented. |
| 3 · Multiplayer | **Partial.** Managed `test_player` launch, restart and stop; same-project test jobs with round barriers and per-participant evidence. Exercised with two real Godot processes. | The fixture uses independent worlds. Match/player APIs, networked demo gameplay, network emulation, and simulated bots were not implemented. |
| 4 · Extensibility | Generated v1 schemas and adapter documentation, authenticated Streamable HTTP, browser pairing with a one-use code, reconnect credentials bound to the instance, and saved PNGs readable as MCP resources. | Adapter-side binary/chunked transfers, event subscriptions, and further engine adapters were not implemented. |

The [tool and capability matrix](capabilities.md) is the source of truth for
available operations and gaps. The demo's design goal is a small repeatable
objective: move along a visible lane, recover the relay, risk sentinel damage
or route around it, and interact with the exit. The same movement and
interaction code handles local play and injected semantic actions.

## Executed checks

| Command or check | Result |
|---|---|
| `cargo +1.100.1 fmt --all -- --check` | Passed. |
| `cargo +1.100.1 clippy --locked --workspace --all-targets -- -D warnings` | Passed. |
| `cargo +1.100.1 test --locked --workspace` | Passed: 8 tests, covering stdio and HTTP, isolation and recovery, auth/Origin/Host rejection, read-only negotiation, browser credential reuse and identity checks, deadlines and cancellation, traversal and symlink rejection, protocol bounds, and sampling percentiles. |
| `cargo +1.100.1 build --locked` | Passed. |
| `npm ci`, `npm run build`, `npm run test:production` in `examples/three` | Passed on Node 24.23.0. Vite warns that the production Three.js bundle exceeds 500 KiB before compression. |
| `GODOT_BIN=<editor> xvfb-run -a npm run test:e2e` in `examples/three` | Passed with Godot 4.7.2 and Playwright Chromium under Linux software rendering. Verified both games as simultaneous runtimes through a standard MCP client. |
| `mcp-inspector --cli --method tools/list --strict --format json …` | Passed with Inspector 2.17.0: 33 discoverable tools, no portability warnings in the final strict run. |
| `game-runtime-mcp schema` and `schema --tools` | Confirmed four contract schemas plus 33 typed MCP tool definitions. |
| `actionlint .github/workflows/ci.yml` | Passed with actionlint 1.7.12 and ShellCheck 0.11.0. |
| `cargo +1.100.1 build --locked --release -p game-runtime-mcp` and `target/release/game-runtime-mcp version` | Passed on Linux, version `0.1.0`. macOS and Windows workflows are defined but have not run in this workspace. |
| `cargo +1.100.1 install --locked --path runtime-cli --root target/install-check --target-dir target` | Passed; installed executable reported `0.1.0`. |
| `python scripts/package-release.py target/release/game-runtime-mcp linux-x86_64 target/dist` | Created a local ZIP and SHA-256 sidecar. The extracted binary reported `0.1.0` and issued a code with `pair` over authenticated Streamable HTTP. |
| Two Linux builds with separate Cargo target directories, `SOURCE_DATE_EPOCH=1796169600`, and `CARGO_INCREMENTAL=0` | `cmp` confirmed identical executables and ZIPs. The ZIP SHA-256 is `b537f91f2e296182e76e6442330685ab738aeb86d01eeb74a3643def22eef30a`. |

The automated client checked real browser pairing, native 640×360 PNGs,
byte-identical downloads of those images via MCP resources, curated state,
entity filtering and pagination, real Three.js keyboard movement, seed application,
81 scripted game ticks, relay collection, health dropping from 3 to 2, exit
completion, log evidence, measured draw-call profile samples, intentional
assertion failure with a PNG, and three barrier rounds with a managed Godot
test client. Before and after screenshots differed on each engine; final
screenshots from replay matched their originals pixel-for-pixel on this
renderer. The Godot production pack excluded the addon and the production
Vite bundle excluded the WebSocket adapter and development pairing UI.

| Demo | Published final screenshot | Pixels changed from start |
|---|---|---:|
| Godot | [PNG](images/signal-vault-godot.png) | 4,919 |
| Three.js | [PNG](images/signal-vault-three.png) | 4,655 |

To reproduce the real-engine report and keep its images, run the documented
E2E test with `KEEP_E2E_ARTIFACTS=1`. It prints the local evidence directory;
each project contains `.runtime-artifacts/` with reports and PNGs. These
files can include live game data and are intentionally ignored by version
control.

## Versions and source checks

Registry versions and compatibility were checked on 2026-12-02. Rust
1.100.1 was confirmed from the
[official stable channel manifest](https://static.rust-lang.org/dist/channel-rust-stable.toml).
The Rust workspace uses [rmcp 3.12.0](https://crates.io/crates/rmcp/3.12.0)
(minimum Rust 1.88), Axum 0.8.9, Tokio 1.54.1, Serde 1.0.229, Schemars
1.2.3, tracing 0.1.44 and Clap 4.6.10, checked against crates.io and built
from `Cargo.lock`. The npm lockfile pins Three.js and its type definitions
0.187.0, Vite 8.4.1, TypeScript 7.0.2, Playwright 1.65.2 and the official
MCP TypeScript SDK 1.32.2. Node 24.23.0 is on the LTS line and satisfies
Vite's runtime requirement. The Godot
[4.7.2 stable archive](https://github.com/godotengine/godot/releases/tag/4.7.2)
was checked against the official release digest before CI setup.

GitHub Actions were checked against the canonical releases:
[checkout v7.0.1](https://github.com/actions/checkout/releases/tag/v7.0.1),
[setup-node v7.2.0](https://github.com/actions/setup-node/releases/tag/v7.2.0),
and [upload-artifact v7.0.2](https://github.com/actions/upload-artifact/releases/tag/v7.0.2).
The workflow pins the commits behind those releases.

## Release automation follow-up

The tagged release now follows Cururu and Device Simulator MCP's cargo-dist
flow, with the tagged-commit CI gate used by Git MCP. Versions are prepared
in a release PR; the separately pushed reviewed tag triggers publication.
Checked [cargo-dist 0.34.0](https://github.com/axodotdev/cargo-dist/releases/tag/v0.34.0),
[git-cliff 2.14.2](https://github.com/orhun/git-cliff/releases/tag/v2.14.2),
[install-action 2.90.12](https://github.com/taiki-e/install-action/releases/tag/v2.90.12)
and [download-artifact 8.0.2](https://github.com/actions/download-artifact/releases/tag/v8.0.2)
upstream. The cargo-dist installer verifies the pinned official archive
digest of each platform.

On a disposable local Git fixture, release preparation synchronized the
Rust and npm versions and lockfiles, generated a dated changelog without
discarding release highlights, and validated the version. `dist plan`
selected only the MCP executable and produced entries for the five native
targets and both installers. `dist build` built and ran the Linux x86‑64
binary, then generated both installer files, a source archive, release
notes, and verified local checksums. All workflows passed actionlint and
ShellCheck. These local checks did not exercise hosted release PR creation,
the four other native release targets, or publication.
