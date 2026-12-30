# HTTP API

EmuFleet has an HTTP server for scripts and MCP clients. It is off by default:
turn it on in Connect or run `emufleet api on`. It listens on `127.0.0.1` only, port `47321` by default.
AI agents can use the same tools through [MCP](mcp.md).

## Authentication

Every request needs `Authorization: Bearer <token>`, except `GET /v1/health`
and `GET /v1/proof`. The app keeps the token in the file `api-token`, readable
only by your user:

| System | Token file |
|---|---|
| macOS | `~/Library/Application Support/emufleet/api-token` |
| Linux | `~/.local/share/emufleet/api-token` |
| Windows | `%LOCALAPPDATA%\com.emufleet.desktop\api-token` |

"Make a new token" in Connect cuts off every client that holds the old one.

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
| `GET /v1/setup` | | What setup still needs (`needs`), and how far a running setup is. |
| `POST /v1/setup` | `{accept_licenses?, image?}` | Install the emulator and a system image, and make a first device. Returns at once. `accept_licenses` is the user's yes to Google's Android SDK license. |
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
| `POST /v1/tools/{name}` | the tool's arguments | Run any of the [60 tools](tools.md). The same call as MCP `tools/call`. |

```sh
TOKEN_FILE="$HOME/Library/Application Support/emufleet/api-token"
curl -H "Authorization: Bearer $(cat "$TOKEN_FILE")" http://127.0.0.1:47321/v1/devices
curl -H "Authorization: Bearer $(cat "$TOKEN_FILE")" \
  -d '{"device_id":"Pixel 8","x":0.5,"y":0.9}' http://127.0.0.1:47321/v1/tools/tap
```

## Macros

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
