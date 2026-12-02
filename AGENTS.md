# Game Runtime MCP conventions

- Keep engine APIs in `adapters/` or `examples/`. Rust protocol types belong
  in `runtime-protocol`; use rmcp for MCP messages, tool schemas and transports.
- Add no command name until it executes through an authorized typed contract.
  Advertise only supported capabilities. Document units, clocks, coordinate
  conventions, caps, and unsupported branches.
- Workspace configs and launch profiles are trusted operator inputs. Never
  log credential values, ingest arbitrary shell/eval commands, or silently
  install adapters into other repositories.
- Keep player input and privileged hooks separate. Clear synthetic inputs on
  cancellation, timeout, and disconnect. Keep adapters out of release output.
- Run the quality gate from [CONTRIBUTING.md](CONTRIBUTING.md) and update the
  capability matrix and evidence for any new runtime operation.
- Use Conventional Commits for the git-cliff changelog. Prepare releases by
  PR, then tag the reviewed commit on `main`: see [release process](docs/releasing.md).
