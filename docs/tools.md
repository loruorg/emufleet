# Tool reference

EmuFleet has 15 tools. An MCP client calls one with `tools/call`, and a script
calls the same one with `POST /v1/tools/{name}` and the arguments as JSON:

```sh
curl -s -H "Authorization: Bearer $(cat "$TOKEN_FILE")" \
  -d '{"app_id": "Notes", "action": "tap", "arguments": {"selector": "text=Save"}}' \
  http://127.0.0.1:47321/v1/tools/control_computer_app
```

`app_id` takes an app id or the exact name. A tool refuses an argument that it
does not have. [openapi.json](openapi.json) has the full JSON Schema of each
tool, and [HTTP API](api.md) the limits.

## Apps

### list_computer_apps

List the Android apps that run as programs of this computer: id, name, package, version, state, options and the last failure. ready is false until set_up_computer_apps has run. Changes nothing.

No arguments.

### set_up_computer_apps

Download what Android apps need to run on this computer, about 700 MB from Google, once. Returns at once. Call list_computer_apps until ready is true. An app that failed with missing_abi needs one more download: pass its abi.

| Argument | Type and meaning |
|---|---|
| `abi` | string. A processor type, such as x86_64, that an app needs. |
| `accept_license` | boolean. true when the user has accepted Google's Android SDK license, https://developer.android.com/studio/terms. |
| `stop` | boolean. Stop the setup that runs. The next one goes on with the download. |

### add_computer_app

Add an Android app to this computer from an APK, a base APK with its splits, or an .apks, .xapk or .apkm archive. The files are copied. A newer version, or another build of the same version, updates the app and keeps its data. outcome is added, updated or exists. The app runs only when it is opened. While ready is false, call set_up_computer_apps after the user has accepted the license.

| Argument | Type and meaning |
|---|---|
| `paths` | array of strings, required. Absolute host paths of the files of one app. |

### open_computer_app

Open an app in a window of this computer, or bring its window to the front. Returns when the app is on the screen, or fails with the reason.

| Argument | Type and meaning |
|---|---|
| `app_id` | string, required. App id from list_computer_apps, or the app's exact name or package name when only one app has it. |

### control_computer_app

Do one action in an open app. Read the screen: view_tree, find {selector}, wait_for {selector, timeout_ms}, wait_for_idle. Use it: tap {selector}, long_press {selector}, type_text {text, selector}, press_key {key: back, home, enter}, swipe {from: [x, y], to: [x, y]}, scroll {x, y, dx, dy}, tap_at {x, y}, pinch. Send something: open_url {url}, send_intent, set_clipboard {text}, open_shortcut {id}, tap_notification {id}. Change the device: rotate {orientation}, set_locale {locale}, set_location, set_battery, set_permission. Look inside: notifications, shortcuts, logs {level, limit}, info, stats, shell {command}. A selector is text=Save, text~=save, id=save, desc=Back, hint=Search or class=Button, joined with &. Points are pixels of a full-size screenshot. https://bareapk.com/docs/control has all actions. Marked destructive.

| Argument | Type and meaning |
|---|---|
| `app_id` | string, required. App id from list_computer_apps, or the app's exact name or package name when only one app has it. |
| `action` | string, required. Name of the action, such as tap. |
| `arguments` | object. Arguments of the action, such as {"selector": "text=Save"}. |

### screenshot_computer_app

Take a picture of an open app. For an agent, max_width 720 and format jpeg make a much smaller reply. Changes nothing.

| Argument | Type and meaning |
|---|---|
| `app_id` | string, required. App id from list_computer_apps, or the app's exact name or package name when only one app has it. |
| `format` | `png`, `jpeg`. Default png. |
| `max_width` | integer, 64 or more. Scale the picture down to this width in pixels. |
| `quality` | integer, 1 to 100. JPEG quality. Default 80. |
| `save_to_directory` | string. Also save the full-size PNG into this absolute host folder. Never overwrites a file. |

### update_computer_app

Rename an app or change how it runs. Only the given fields change. Theme and network change an open app at once. Other changes wait for its next start, and needsRestart is true until then.

| Argument | Type and meaning |
|---|---|
| `app_id` | string, required. App id from list_computer_apps, or the app's exact name or package name when only one app has it. |
| `adb` | boolean. Let adb, Appium and Android Studio on this computer connect to the app. The answer has the address in adbAddress. It stays the same, and works while the app is open. |
| `folder` | string or null. Absolute path of a folder of this computer. The app sees it as /sdcard/Computer. null shares none. |
| `microphone` | boolean. Let the app hear the microphone of this computer. |
| `name` | string. A name to show. An empty one brings the app's own name back. |
| `notifications` | boolean. Show the app's notifications as notifications of this computer. |
| `online` | boolean. false takes the app off the network. |
| `route_id` | string or null. Send the app's traffic through this route from list_routes. null sends it direct. |
| `sound` | boolean. |
| `theme` | `system`, `light`, `dark`. |

### duplicate_computer_app

Make a second entry of an app with data of its own, for a second account. Both can be open at the same time. Returns the new app.

| Argument | Type and meaning |
|---|---|
| `app_id` | string, required. App id from list_computer_apps, or the app's exact name or package name when only one app has it. |

### close_computer_app

Close an app. It has 3 seconds to save its data. Returns when it is closed.

| Argument | Type and meaning |
|---|---|
| `app_id` | string, required. App id from list_computer_apps, or the app's exact name or package name when only one app has it. |

### remove_computer_app

Remove an app from EmuFleet and delete all its data. This cannot be undone. Other entries of the same app stay. Marked destructive.

| Argument | Type and meaning |
|---|---|
| `app_id` | string, required. App id from list_computer_apps, or the app's exact name or package name when only one app has it. |

## Routes

### list_routes

List the saved proxies and VPNs. Passwords and keys are never returned. Changes nothing.

No arguments.

### add_proxy

Save a proxy. Give a link (a proxy line or a share link), or protocol, host and port.

| Argument | Type and meaning |
|---|---|
| `cipher` | string. Shadowsocks cipher, such as chacha20-ietf-poly1305. |
| `host` | string. |
| `link` | string. A line such as host:port:user:pass, or a link such as socks5://user:pass@host:1080, ss://..., vless://..., vmess://... or trojan://.... |
| `name` | string. Display name. Default: the link name, else host:port. |
| `password` | string. |
| `port` | integer, 1 to 65535. |
| `protocol` | `http`, `https`, `socks4`, `socks5`, `shadowsocks`, `vless`, `vmess`, `trojan`. |
| `tags` | array of strings. |
| `username` | string. |

### import_routes

Save every valid route in a text: proxy lines, share links, a JSON export or WireGuard configs. Routes that are already saved are skipped.

| Argument | Type and meaning |
|---|---|
| `text` | string, required. One proxy or link per line, a JSON export, or one or more WireGuard .conf texts. |
| `default_protocol` | `http`, `https`, `socks4`, `socks5`, `shadowsocks`, `vless`, `vmess`, `trojan`. |

### check_route

Send one HTTPS request through a route. Returns the exit address, country and latency.

| Argument | Type and meaning |
|---|---|
| `route_id` | string, required. Route id from list_routes. |

### delete_route

Delete a saved route. Refused while an app uses it. Marked destructive.

| Argument | Type and meaning |
|---|---|
| `route_id` | string, required. Route id from list_routes. |
