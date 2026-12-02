# Install the Game Runtime MCP binary

1. Download the archive for your operating system and its `.sha256` file.
   Compare the published digest with `sha256sum <archive>` on Linux,
   `shasum -a 256 <archive>` on macOS or `Get-FileHash <archive>` in PowerShell.
2. Extract the executable and put it in a user-owned directory on your
   `PATH`, or configure your MCP client with its absolute path. On Linux
   and macOS, ensure the file is executable.
3. Run `game-runtime-mcp version`. Run `game-runtime-mcp init` in a trusted
   game project to write a disabled development configuration.
4. Consult the source repository's README for the Godot and Three.js
   adapters, development setup, and MCP client configuration examples.

For client setup, the executable command is `game-runtime-mcp serve --config
/absolute/path/to/game-runtime.toml`. The project token is read from the
environment variable declared in its TOML configuration. No model provider
or Astra integration is required.
