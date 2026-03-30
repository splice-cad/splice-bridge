<p align="center">
  <img src="https://splice-cad.com/icons/bundle-icon.svg" alt="Splice CAD" width="80" />
</p>

# splice-bridge

Standalone WebSocket router for [Splice CAD](https://splice-cad.com) MCP agents. Enables multiple AI agents to work on different projects simultaneously with live canvas updates.

## Why

The [@splice-cad/mcp](https://github.com/splice-cad/splice-cad-mcp) server includes an embedded WebSocket bridge for live canvas commands. This works for a single agent, but the bridge binds a port — so two MCP server instances can't run simultaneously.

`splice-bridge` solves this by running as a standalone router. Multiple MCP servers connect to it as clients, and it routes commands to the correct browser tab by namespace.

```
  Agent A (Claude Code)          Agent B (Cursor)
       |                              |
  MCP Server A                   MCP Server B
       |                              |
       +---------- splice-bridge -----+    <- Rust binary on :9876
                       |
            +----------+----------+
            |                     |
       Browser Tab 1         Browser Tab 2
       (project:abc)         (project:xyz)
```

## Installation

### From GitHub releases

Download the binary for your platform from [Releases](https://github.com/splice-cad/splice-bridge/releases):

| Platform | Binary |
|----------|--------|
| macOS (Apple Silicon) | `splice-bridge-aarch64-apple-darwin` |
| macOS (Intel) | `splice-bridge-x86_64-apple-darwin` |
| Linux (x64) | `splice-bridge-x86_64-unknown-linux-gnu` |
| Windows (x64) | `splice-bridge-x86_64-pc-windows-msvc.exe` |

### From source

```bash
cargo install --git https://github.com/splice-cad/splice-bridge
```

### Bundled with @splice-cad/mcp

The MCP npm package automatically downloads and manages `splice-bridge`. No manual installation needed for most users — the MCP server starts the bridge automatically if it's not already running.

## Usage

```bash
splice-bridge
```

That's it. Listens on `127.0.0.1:9876` by default. Browser tabs and MCP servers connect automatically.

### Options

```
splice-bridge [OPTIONS]

Options:
  -p, --port <PORT>            Port to listen on [env: SPLICE_BRIDGE_PORT] [default: 9876]
      --secret <SECRET>        Shared secret for authentication [env: SPLICE_BRIDGE_SECRET]
      --info-file <INFO_FILE>  Path to bridge info JSON [default: ~/.splice-bridge.json]
  -h, --help                   Print help
```

### How it works

1. Start `splice-bridge` (or let the MCP server start it automatically)
2. Open your project in Splice and enable **Settings > AI Agent Bridge > On**
3. The browser tab connects to `splice-bridge` and registers with its project namespace
4. Start your AI agent — the MCP server detects `splice-bridge` is running and connects as a client
5. Agent commands are routed through `splice-bridge` to the correct browser tab
6. Results are routed back to the originating agent

### Multi-agent setup

1. Start `splice-bridge` once
2. Open project A in one browser tab, project B in another
3. Start Agent A targeting project A, Agent B targeting project B
4. Each agent's commands route to the correct tab automatically

### Bridge info file

On startup, `splice-bridge` writes `~/.splice-bridge.json`:

```json
{
  "port": 9876,
  "pid": 12345,
  "started_at": 1774890667
}
```

The MCP server reads this file to discover the bridge. The file is cleaned up on shutdown.

## Protocol

### Client types

**Browser tabs** register with a namespace:
```json
{ "type": "register", "namespace": "project:abc-123", "label": "My Project" }
```

**MCP agents** register as command sources:
```json
{ "type": "register_agent", "label": "Claude Code" }
```

### Message routing

Commands from agents include a `namespace` to target a specific browser tab:
```json
{ "type": "command_batch", "id": "uuid", "namespace": "project:abc", "commands": [...] }
```

If no namespace is specified, the most recently connected browser tab is used as the default.

Results are automatically routed back to the originating agent by correlation ID.

### Backward compatibility

The protocol is fully backward compatible with the embedded bridge in `@splice-cad/mcp`. Browser tabs use the same `register`, `command`, `command_batch`, `query`, and `result` message types. No frontend changes are needed.

## Security

- Binds to `127.0.0.1` only — not accessible from the network
- Optional shared secret (`SPLICE_BRIDGE_SECRET`) for authentication
- One browser tab per namespace — new connections replace old ones

## Development

```bash
cargo build --release
./target/release/splice-bridge --port 9877
```

Enable debug logging:
```bash
RUST_LOG=splice_bridge=debug splice-bridge
```

## License

MIT
