# MCP clients and Astra

The [README](../README.md) shows a portable stdio setup using a `command` and
an `args` array. For clients that support Streamable HTTP and custom
authorization headers, point at the local `/mcp` endpoint and supply the
separate controller bearer token. The server does not require a particular
client, model (including GPT‑6), or paid service. The MCP client may use any
model that it supports for tool calls.

Game Runtime MCP does not invoke a language model or require an API key from a
model provider. An MCP client can drive it with OpenAI, Anthropic, Gemini, a
local model, or conventional automation without a model at all, provided the
client can make the required MCP calls. Showing inline screenshots also
depends on the client's image support; the screenshot resource can still be
retrieved and saved without a vision model.

Reviewed on 2026-12-02:

- [`astra-cli-agent`](https://pypi.org/project/astra-cli-agent/) documents a
  YAML `mcp.servers` list in `~/.astra/config.yaml` and an `astra mcp tools`
  command to list its MCP tools.
- [`astra-coder`](https://www.npmjs.com/package/astra-coder) documents
  `~/.astra/mcp.json` with a `servers` map.
- [AstraCode for VS Code](https://marketplace.visualstudio.com/items?itemName=Astracode.astracode)
  documents trusted workspaces and a separate `sandbox/mcp/servers.json` catalog.

These are different clients. No Astra-specific file is included because the
specification does not identify which product or version is intended. The
official Inspector and official Rust and TypeScript MCP clients are used for
interoperability checks.
