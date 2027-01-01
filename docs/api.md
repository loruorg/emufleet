# HTTP API

EmuFleet has an HTTP server for scripts and MCP clients. It is off by default:
turn it on in Connect or run `emufleet api on`. It listens on `127.0.0.1` only,
port `47321` by default. AI agents can use the same tools through [MCP](mcp.md).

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
| `add_computer_app` | 1 to 200 absolute paths, all of one app. |
| `control_computer_app` | An action ends after 90 s at most. |
| `screenshot_computer_app` | `max_width` 64 or more. JPEG quality 1 to 100, default 80. |
| `import_routes` | 512 KiB of text. |

## REST

JSON in and out. `GET /v1/openapi.json` describes every route here and every
tool.

| Method and path | Body | Does |
|---|---|---|
| `GET /v1/health` | | `{ok, version}`. No token needed. |
| `GET /v1/apps` | | Whether the setup is done (`ready`), how far a running setup is, and the apps. |
| `GET /v1/routes` | | Saved proxies and VPNs. No passwords or keys. |
| `POST /v1/routes` | `{link?, protocol?, host?, port?, username?, password?, cipher?, name?, tags?}` | Save a proxy from a link, or from `protocol`, `host` and `port`. |
| `POST /v1/routes/import` | `{text, default_protocol?}` | Save each valid route in the text. Returns `added`, `ids`, `duplicates` and `errors`. |
| `POST /v1/routes/{route_id}/check` | | Check the route. Returns the exit address, country and latency. |
| `DELETE /v1/routes/{route_id}` | | Delete a route. Refused with 409 while an app uses it. |
| `POST /v1/tools/{name}` | the tool's arguments | Run any [tool](tools.md). The same call as MCP `tools/call`. |
| `POST /v1/api/off` | | Turn this API off. The app stays open. `emufleet api on` turns it on again. |

```sh
TOKEN_FILE="$HOME/Library/Application Support/emufleet/api-token"
curl -H "Authorization: Bearer $(cat "$TOKEN_FILE")" http://127.0.0.1:47321/v1/apps
curl -H "Authorization: Bearer $(cat "$TOKEN_FILE")" \
  -d '{"app_id":"Notes","action":"tap","arguments":{"selector":"text=Save"}}' \
  http://127.0.0.1:47321/v1/tools/control_computer_app
```

## Answers

An app has a `state`: `stopped`, `starting`, `running` or `closing`. After a
start or a run that failed, `failure` has its `kind` and its `message`.

`screenshot_computer_app` answers the image as `image_base64` with its
`mime_type`. With `save_to_directory` it saves the full-size PNG there and
answers the `path` instead.

An error is `{"error": {"kind": "...", "message": "..."}}`. The message says
what to do. The HTTP status tells the group:

| HTTP | `kind` | Meaning |
|---|---|---|
| 400 | `invalid_argument`, `invalid`, `not_an_app` | An argument is wrong or missing, or the file is no Android app. |
| 401 | `unauthorized` | No token, or an old one. |
| 403 | `forbidden` | The `Host` or `Origin` header is not local. |
| 404 | `not_found` | No app, route or tool has this name. |
| 409 | `setup_needed`, `missing_abi`, `assigned` and others | Something has to come first: the setup, a download, or an app that lets go of a route. |
| 503 | `unavailable`, `network` | The API has no token yet, or a download from Google failed. |
| 500 | `failed` and others | Something else. |
