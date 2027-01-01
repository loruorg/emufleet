# MCP server

EmuFleet has an MCP server. An AI agent uses its tools to open and control
Android apps on this computer. The server is part of the app, listens on
`127.0.0.1` only, and is off until you turn on "Local API and MCP" in Connect
or run `emufleet api on`.

## Add EmuFleet to an AI client

In Connect, open "Add to AI clients" and select Add. EmuFleet writes the entry
for 31 clients.

The same from a shell:

```sh
emufleet connect               # the clients, and which have EmuFleet
emufleet connect claude-code
```

Another client that starts a local command takes `emufleet-mcp` with no
arguments.

Homebrew and Scoop put `emufleet-mcp` on the PATH, and the deb and rpm packages
install it in `/usr/bin`. After a DMG or an installer, use the full path:
`/Applications/EmuFleet.app/Contents/MacOS/emufleet-mcp` on macOS,
`%LOCALAPPDATA%\EmuFleet\emufleet-mcp.exe` on Windows. For the AppImage, the
command is the path of the file with the argument `--mcp-stdio`, and for Nix
`nix run github:loruorg/emufleet -- --mcp-stdio`. The same entry as JSON:

```json
{
  "mcpServers": {
    "emufleet": { "command": "/Applications/EmuFleet.app/Contents/MacOS/emufleet-mcp" }
  }
}
```

For a client that uses HTTP:

```json
{
  "mcpServers": {
    "emufleet": {
      "type": "http",
      "url": "http://127.0.0.1:47321/mcp",
      "headers": { "Authorization": "Bearer <token>" }
    }
  }
}
```

The token is in the [token file](api.md#authentication) of the app.

## Tools

| Area | Tools |
|---|---|
| Apps | `list_computer_apps`, `set_up_computer_apps`, `add_computer_app`, `open_computer_app`, `control_computer_app`, `screenshot_computer_app`, `update_computer_app`, `duplicate_computer_app`, `close_computer_app`, `remove_computer_app` |
| Phones | `list_phones`, `get_phone`, `list_phone_models`, `list_phone_countries`, `create_phone`, `update_phone`, `reset_phone`, `renew_phone_identifiers`, `move_phone`, `duplicate_phone`, `remove_phone` |
| Routes | `list_routes`, `add_proxy`, `import_routes`, `check_route`, `delete_route` |

The [tool reference](tools.md) has the arguments of each tool.

`control_computer_app` passes one action to an open app, such as
`{"action": "tap", "arguments": {"selector": "text=Save"}}`. BareAPK has
[a list of the actions](https://bareapk.com/docs/control). `update_phone` with a
`route_id` sends the apps of a phone through a proxy or a VPN. The route tools
never return a password, key or share link.

`control_computer_app`, `remove_computer_app`, `reset_phone`,
`renew_phone_identifiers`, `remove_phone` and `delete_route` are marked
destructive.

## Transports

`POST /mcp` is a Streamable HTTP endpoint with JSON responses. It supports the
stateless protocol `2026-07-28`, and the versions with a handshake:
`2025-11-25`, `2025-06-18`, `2025-03-26` and `2024-11-05`.
`GET /mcp` returns 405: the server does not push messages.

`emufleet-mcp` is a stdio bridge for clients that start a local command. The
app executable with `--mcp-stdio` is the same bridge. It forwards each message
to the running app, reads the port and the token from the app's data folder,
and opens no window. Set `EMUFLEET_DATA_DIR` for the bridge when the app runs
with a custom data folder.

While the app is off, the bridge answers `initialize`, `ping` and `tools/list`
itself, so the client keeps the server, and answers each tool call with a tool
error that says to open EmuFleet. With "Start EmuFleet from AI clients" on in
Connect, a tool call starts the app and waits up to 40 seconds for its API.

## How EmuFleet edits client files

- Add writes one entry named `emufleet` into the client's global MCP config
  file. The entry has the MCP address and the token. Claude Desktop and fx get
  the stdio bridge instead, because their config cannot send the token.
- Before each write the app shows the lines that change in each file, with the
  token as dots, and waits for a yes. The file as it was stays beside it as
  `<name>.emufleet-backup`.
- Add to all adds EmuFleet to each installed client that does not have it, and
  updates old entries. Remove from all removes it from each client.
- Update changes only the address, the token header and the command of an
  entry. Other keys and other headers in the entry stay.
- EmuFleet changes only its own entry. Comments, key order and other servers
  stay, in Goose's YAML file too. A file that EmuFleet cannot parse stays
  unchanged, and the row shows why.
- A file that holds the token is readable only by your user.
- A new token, a new port, turning the API on, and each app start update every
  client that has EmuFleet.
- A client counts as installed when its config folder exists. EmuFleet makes
  a missing config file only for an installed client. Variables that move a
  client's folder, such as `CODEX_HOME`, are read from your login shell when
  the app was opened from the Finder or a launcher.
- Adding a client while the API is off turns the API on.

"Use the bridge for all clients" in Connect gives every client the stdio
bridge, so no client config holds the token. Make a new token after you turn it
on, so old copies stop working.

EmuFleet does not write a bridge path that goes away: a disk image, a download
that macOS keeps apart (App Translocation), or a temporary folder. Move the app
to Applications first.

Restart a client after a change so that it loads EmuFleet.

Supported clients: Claude Desktop, LM Studio, Warp, Cursor, VS Code, Windsurf,
Zed, Antigravity, Cline, Continue, Claude Code, Codex, Gemini CLI, GitHub
Copilot CLI, Amp, Auggie, Cline CLI, Crush, Factory Droid, fx, Goose, Grok
Build, Junie, Kilo Code, Kimi Code, Kiro, Mastra Code, MCPorter, OpenCode, Pi
and Qwen Code.

## Examples in the app

Connect > API examples has requests for cURL, JavaScript, Python, Go and
PowerShell with the real address. Each example reads the token from the token
file when it runs, so neither the screen nor a copy holds the token. "Try it"
sends a read request to the running API and shows the status, the time and the
answer. The OpenAPI row copies the document address or saves the document to
the Downloads folder.
