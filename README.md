# MCP-PC-CONTROL

MCP (Model Context Protocol) server written in **Rust** that lets an AI agent fully control a Windows PC: mouse, keyboard, windows, clipboard, screenshots and shell commands.

Plug it into any MCP client (Claude Code, Claude Desktop, or any other MCP-compatible agent) and the model can see the screen and act on it.

## Features

- **Mouse**: move (absolute and relative), click, double click, triple click, mouse down/up, drag and drop, scroll, get cursor position
- **Keyboard**: type text, press keys, key combos (Ctrl+C...), key down/up for holds
- **Screen**: full screenshot, region screenshot, pixel color, screen size, multi-monitor listing
- **Windows**: list open windows, focus a window
- **Clipboard**: read and write
- **System**: run shell commands

## Build

Requires the Rust toolchain.

```powershell
.\build.ps1
```

or manually:

```bash
cargo build --release
```

## Usage with Claude Code

Add the server to your MCP configuration:

```json
{
  "mcpServers": {
    "pc-control": {
      "command": "path/to/mcp-pc-control.exe"
    }
  }
}
```

The tools then appear as `pc-control` tools (screenshot, click, type_text, key_combo, list_windows, ...).

## Security note

This server gives the connected model full control of the machine (input, screen, shell). Only run it with clients you trust, on machines you own.
