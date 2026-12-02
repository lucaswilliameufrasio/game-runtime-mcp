# Contributing

Use the pinned Rust toolchain and dependency lockfiles. Keep protocol wire
changes versioned and add contract tests before changing registration or
request shapes. Use rustfmt and run:

```sh
cargo +1.100.1 fmt --all -- --check
cargo +1.100.1 clippy --locked --workspace --all-targets -- -D warnings
cargo +1.100.1 test --locked --workspace
cargo +1.100.1 build --locked
```

Validate the real gameplay path with Node 24.23.0, Godot 4.7.2 editor, and
Playwright Chromium:

```sh
cd examples/three
npm ci
npm run build
npm run test:production
npx playwright install chromium
GODOT_BIN=/absolute/path/to/godot xvfb-run -a npm run test:e2e
```

On Linux use `xvfb-run`, or remove it in an existing graphical session. The
real-engine job in CI pins the official Linux Godot editor archive and checks
its digest. Set `CHROMIUM_BIN` if you are using an existing Chromium binary.
`KEEP_E2E_ARTIFACTS=1` retains the temporary evidence directory; failures
always retain it.

Contributions should include only curated logs and synthetic local game data.
Do not commit generated build output, engine caches, local configurations,
test screenshots, or tokens. For security issues, contact repository
maintainers privately rather than posting a credential or live configuration.
