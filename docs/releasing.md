# Release process

Game Runtime MCP follows the Rust release flow used by Cururu and Device
Simulator MCP: open a release PR, review it, then tag the reviewed commit on
`main`. As in Git MCP, publication also waits for the quality checks on the
exact tagged commit.

## Prepare and publish

1. In the GitHub repository, create a `release` environment and configure its
   required reviewers if the repository plan supports them. Allow GitHub
   Actions to open pull requests. Protect `main` and restrict who can create
   or move release tags using the repository's rulesets.
2. On `main`, run **Actions → Prepare Release** with a stable version
   (`0.1.0` or `v0.1.0`). The workflow updates the Rust workspace and
   Three.js package versions and lockfiles, generates release notes with
   git-cliff, and opens or resumes `release/vX.Y.Z`. It dispatches CI on
   that branch because changes made with `GITHUB_TOKEN` do not trigger
   normal push or PR workflows.
3. Review the changelog and wait for CI, then merge. Fetch the updated
   `main` and tag the reviewed commit:

   ```sh
   git switch main
   git pull --rebase
   git tag -a v0.1.0 -m "release v0.1.0"
   git push origin v0.1.0
   ```

4. The **Release** workflow checks stable SemVer, version consistency, a
   dated changelog entry, and ancestry from `main`. It runs reusable CI at
   the tagged commit before cargo-dist builds the native archives on Linux
   (x86‑64 and ARM64), macOS (Intel and Apple Silicon), and Windows
   (x86‑64). The final job publishes the archives, checksums, and shell /
   PowerShell installers to GitHub Releases after any approval configured
   for the `release` environment. Installers use the repository running
   the release and install under Cargo's bin directory by default.
5. Check the release assets and test the appropriate installer from a clean
   machine. If publication failed before a release existed, run **Release**
   manually from `main` against the same tag. The workflow verifies the
   tag again and does not replace an existing release.

Commit messages use Conventional Commits. `cliff.toml` groups changes for
review. The release process does not configure a model provider, install
game adapters, or require Astra.

## Local binary without GitHub

```sh
cargo +1.100.1 build --locked --release -p game-runtime-mcp
./target/release/game-runtime-mcp version
python3 scripts/package-release.py target/release/game-runtime-mcp linux-x86_64 target/dist
```

The last command packages a local ZIP with its SHA‑256 sidecar. Use
`macos-arm64` or `windows-x86_64` when building that local package natively;
the Windows executable ends in `.exe`. This local package is independent of
the tagged cargo-dist workflow.

Use the same source, compiler, lockfiles, target, and system toolchain to
reproduce a build. Two local Linux builds of the initial distribution
matched byte for byte, as described in the
[implementation report](implementation-report.md); cross-platform binaries
are not expected to match one another.
