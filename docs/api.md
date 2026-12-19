# Local API and MCP

EmuFleet has an HTTP server for scripts and MCP clients. It is off by default.
Turn it on in the app. It listens on `127.0.0.1` only, port `47321` by default.

## Authentication

Every request needs `Authorization: Bearer <token>`, except `GET /v1/health`
and `GET /v1/proof`. The app keeps the token in the file `api-token` in its
data folder, readable only by your user. Make a new token in the app to cut
off every client; the app asks first.

`GET /v1/proof?nonce=<hex>` answers `{proof}`, a hash of the nonce and the
token. The stdio bridge asks for it before it sends the token, so a program
that took the port while the app is off never gets the token.

The server refuses a request with a `Host` other than `127.0.0.1:<port>` or
`localhost:<port>`, and a request with an `Origin` other than
`http://127.0.0.1:<port>` or `http://localhost:<port>`. It sends no CORS
headers, so web pages cannot use it.

## Limits

| What | Limit |
|---|---|
| Request body | 1 MB |
| `shell` | Timeout 1 to 120 s, default 30. Output cut at 64 KiB per stream. Command 8 KiB at most. |
| `logcat_tail` | 1 to 5000 lines, default 200. Output cut at its last 512 KiB. |
| `import_routes` | 512 KiB of text. |
| `type_text` | 2000 characters. |
| `tap`, `swipe` | Hold and duration 10 s at most. |
| `wait_for_boot` | 1 to 600 s, default 180. |
| `open_url` | A link with a scheme, 4096 bytes at most, no spaces. |
| `import_media` | 1 to 200 absolute paths. |
| `screenshot` | `max_width` 64 or more. JPEG quality 1 to 100, default 80. |
| `create_macro` | 10000 steps. Delays and waits 1 h at most. |
| `run_macro` | Speed 0.25 to 4. `repeat` 1 to 100000. |

## REST

JSON in and out. Errors are `{"error": {"kind": "...", "message": "..."}}` with
a matching HTTP status. `{id}` is a device id or the device's exact display
name. `GET /v1/openapi.json` describes every route.

| Method and path | Body or query | Does |
|---|---|---|
| `GET /v1/health` | | `{ok, version}`. No token needed. |
| `GET /v1/devices` | | List devices. |
| `POST /v1/devices` | `{profile_id, image, name?}` | Create a device. `image` is a package id from `/v1/images`. |
| `GET /v1/devices/{id}` | | One device. |
| `DELETE /v1/devices/{id}` | | Delete a stopped device. |
| `POST /v1/devices/{id}/start` | `{headless?}` | Start. Then call the `wait_for_boot` tool. |
| `POST /v1/devices/{id}/stop` | | Stop. |
| `POST /v1/devices/{id}/screenshot` | `{save_to_directory?, max_width?, format?, quality?}` | The image as `image_base64` with its `mime_type`, or saved to the folder (full-size PNG) and returned as `path`. `format` is `png` or `jpeg`. |
| `POST /v1/devices/{id}/shell` | `{command, timeout_seconds?}` | Run with the device's `sh`. |
| `POST /v1/devices/{id}/install` | `{path, reinstall?, grant_permissions?, allow_test?, allow_downgrade?}` | Install an APK, APKS, XAPK or AAB from an absolute host path. |
| `POST /v1/devices/{id}/location` | `{latitude, longitude, altitude?}` | Set the GPS position. |
| `GET /v1/devices/{id}/snapshots` | | List snapshots. |
| `POST /v1/devices/{id}/snapshots` | `{name}` | Save a snapshot. |
| `POST /v1/devices/{id}/snapshots/{name}/load` | | Load a snapshot. |
| `GET /v1/devices/{id}/logcat` | `?lines=N` | Last N log lines. |
| `GET /v1/images` | | Installed system images. |
| `GET /v1/catalog` | `?q=text` | Device profiles. |
| `GET /v1/routes` | | Saved proxies and VPNs, and the route of each device. No passwords or keys. |
| `POST /v1/routes` | `{link?, protocol?, host?, port?, username?, password?, cipher?, name?, tags?}` | Save a proxy from a link, or from `protocol`, `host` and `port`. |
| `POST /v1/routes/import` | `{text, default_protocol?}` | Save each valid route in the text. Returns `added`, `ids`, `duplicates` and `errors`. |
| `POST /v1/routes/{route_id}/check` | | Check the route. Returns the exit address, country, latency and `dnsReachable`. |
| `DELETE /v1/routes/{route_id}` | | Delete a route. Refused with 409 while a device uses it. |
| `POST /v1/devices/{id}/route` | `{route_id?}` | Send the device through a route. No `route_id`, or `null`, sends it direct. A running device changes at once. |
| `POST /v1/tools/{name}` | the tool's arguments | Run any MCP tool below. The same call as MCP `tools/call`. |

```sh
TOKEN_FILE="$HOME/Library/Application Support/emufleet/api-token"
curl -H "Authorization: Bearer $(cat "$TOKEN_FILE")" http://127.0.0.1:47321/v1/devices
curl -H "Authorization: Bearer $(cat "$TOKEN_FILE")" \
  -d '{"device_id":"Pixel 8","x":0.5,"y":0.9}' http://127.0.0.1:47321/v1/tools/tap
```

## MCP

`POST /mcp` is a Streamable HTTP MCP endpoint with JSON responses. It supports
protocol versions `2025-11-25`, `2025-06-18`, `2025-03-26` and `2024-11-05`.
`GET /mcp` returns 405: the server does not push messages.

| Area | Tools |
|---|---|
| Devices | `list_devices`, `get_device`, `create_device`, `delete_device`, `start_device`, `stop_device`, `restart_device`, `open_window`, `wait_for_boot`, `clone_device`, `wipe_device`, `pause_device`, `resume_device` |
| Images and profiles | `list_images`, `install_image`, `list_device_profiles` |
| Screen and input | `screenshot`, `tap`, `swipe`, `type_text`, `press_key`, `rotate`, `shake_device`, `open_url`, `start_recording`, `stop_recording` |
| Gallery and eco | `import_media`, `set_eco_mode` |
| Apps and files | `install_apk`, `list_apps`, `launch_app`, `uninstall_app`, `push_file`, `pull_file` |
| Shell and logs | `shell`, `logcat_tail` |
| Hardware | `battery`, `list_sensors`, `set_sensor`, `set_location`, `set_network` |
| Snapshots | `list_snapshots`, `save_snapshot`, `load_snapshot`, `delete_snapshot` |
| Network | `add_port_forward`, `get_device_route`, `list_routes`, `add_proxy`, `import_routes`, `check_route`, `assign_route`, `delete_route` |
| Macros | `list_macros`, `get_macro`, `create_macro`, `delete_macro`, `run_macro`, `stop_macro`, `macro_status` |

`tap` and `swipe` take points as fractions of the screen, from 0 to 1: `x /
width` and `y / height` on a screenshot, scaled or not. `install_image` starts
the download and returns; call `list_images` until the image is there.
`battery` with only `device_id` reads the battery. `rotate` with no
orientation turns a quarter turn. `pause_device` freezes the VM; adb commands
to a paused device fail until `resume_device`. `open_url` sends an
`android.intent.action.VIEW` intent and fails when no app opens the link.
`import_media` copies photos and videos to the gallery folders and other files
to Download. `set_eco_mode` returns the devices in the background now.

A macro step is `{kind, delayMs, ...}`: wait `delayMs`, then do the step.
`kind` is `tap`, `longPress`, `swipe`, `scroll`, `touch`, `key`, `text`,
`wait`, `launchApp`, `shell` or `screenshot`. Positions are fractions of the
screen, so one macro plays on every screen size and turn. `run_macro` takes
one of `device_ids`, `sync_group_id` or `all_running`, and at most one of
`repeat`, `until_stopped` or `duration_ms`. It returns the run at once.
`macro_status` gives the loop and step of each device. A device that stops
ends its part of the run with an error.

```sh
curl -H "Authorization: Bearer $(cat "$TOKEN_FILE")" -d '{"name":"Home twice",
  "steps":[{"kind":"key","key":"HOME","delayMs":0},
           {"kind":"tap","x":0.5,"y":0.5,"delayMs":500}]}' \
  http://127.0.0.1:47321/v1/tools/create_macro
curl -H "Authorization: Bearer $(cat "$TOKEN_FILE")" \
  -d '{"macro_id":"Home twice","all_running":true,"repeat":2}' \
  http://127.0.0.1:47321/v1/tools/run_macro
```

`delete_device`, `wipe_device`, `uninstall_app`, `delete_snapshot`, `shell`,
`save_snapshot`, `load_snapshot`, `delete_route` and `delete_macro` are marked
destructive.
The route tools never return a password, key or share link. See
[routes.md](routes.md) for what a route covers.

The app has controls that no tool has yet: hardware and disk editing,
clipboard, locale and properties, GPS route playback, calls and SMS,
fold and biometrics, live log streams, file browsing, fan-out and batches,
sync groups, and snapshot export and import.

### Add to AI clients

Connect > Add to AI clients lists the supported AI clients, grouped as desktop
apps, editors, editor extensions and command-line tools. Each row shows one
state: Not installed, Ready to add, Added or Update needed.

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

Connect > API examples has requests for cURL, JavaScript, Python, Go and
PowerShell with the real address. Each example reads the token from the token
file when it runs, so neither the screen nor a copy holds the token. Try it
sends a read request to the running API and shows the status, the time and the
answer. The OpenAPI row copies the document address or saves the document to
the Downloads folder.

### Add a client by hand

Claude Code, through the stdio bridge, with no token on the command line:

```sh
claude mcp add emufleet -- "/Applications/EmuFleet.app/Contents/MacOS/emufleet" --mcp-stdio
```

Other clients, over HTTP:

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

### Stdio bridge

For clients that only start stdio servers, run the app executable with
`--mcp-stdio`, or the `emufleet-mcp` binary when it is beside the app (a
development build has it). Both forward each message to the running app,
reading the port and token from the app's data folder, and open no window.

While the app is off, the bridge answers `initialize`, `ping` and `tools/list`
itself, so the client keeps the server, and answers each tool call with a tool
error that says to open EmuFleet. With "Start EmuFleet from AI clients" on in
Connect, a tool call starts the app and waits up to 40 seconds for its API.

```json
{
  "mcpServers": {
    "emufleet": {
      "command": "/Applications/EmuFleet.app/Contents/MacOS/emufleet",
      "args": ["--mcp-stdio"]
    }
  }
}
```

Connect > Add to AI clients > Other client shows this entry with the real path
for the installed app.

Set `EMUFLEET_DATA_DIR` for the bridge when the app runs with a custom data
folder.
