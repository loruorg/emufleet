# Tool reference

EmuFleet has 60 tools. An MCP client calls one with `tools/call`, and a script
calls the same one with `POST /v1/tools/{name}` and the arguments as JSON:

```sh
curl -s -H "Authorization: Bearer $(cat "$TOKEN_FILE")" \
  -d '{"device_id": "Pixel 10", "x": 0.5, "y": 0.9}' \
  http://127.0.0.1:47321/v1/tools/tap
```

`device_id` takes a device id or the exact display name. A tool refuses an
argument that it does not have. [openapi.json](openapi.json) has the full JSON
Schema of each tool, and [HTTP API](api.md) the limits.

## Devices

### list_devices

List every emulator EmuFleet manages, with its id, name, status, API level and console port. Changes nothing.

No arguments.

### get_device

Get one device record. Changes nothing.

| Argument | Required | Type | Meaning |
|---|---|---|---|
| `device_id` | yes | string | Device id from list_devices, or the device's exact display name. |

### create_device

Create a device from a hardware profile (list_device_profiles) and an installed system image (list_images).

| Argument | Required | Type | Meaning |
|---|---|---|---|
| `profile_id` | yes | string | Profile id from list_device_profiles. |
| `image` | yes | string | Installed image package id from list_images, such as system-images;android-35;google_apis;arm64-v8a. |
| `name` | no | string | Display name. Default: the profile's name. |

### start_device

Start a stopped device. Returns when the emulator process is launched; the device then boots, which takes from seconds to minutes. Poll get_device until status is "running".

| Argument | Required | Type | Meaning |
|---|---|---|---|
| `device_id` | yes | string | Device id from list_devices, or the device's exact display name. |
| `headless` | no | boolean | Run without an emulator window. Default false. |

### wait_for_boot

Wait until a started device has finished its boot. Returns the device record when its status is "running", or fails when it stops, fails or the time runs out. Changes nothing.

| Argument | Required | Type | Meaning |
|---|---|---|---|
| `device_id` | yes | string | Device id from list_devices, or the device's exact display name. |
| `timeout_seconds` | no | integer, 1 to 600 |  |

### stop_device

Stop a running device.

| Argument | Required | Type | Meaning |
|---|---|---|---|
| `device_id` | yes | string | Device id from list_devices, or the device's exact display name. |

### restart_device

Restart the Android system of a running device. The device keeps its record, its live screen and its route. Its status goes to "booting", then "running". Poll get_device until status is "running".

| Argument | Required | Type | Meaning |
|---|---|---|---|
| `device_id` | yes | string | Device id from list_devices, or the device's exact display name. |

### pause_device

Freeze a running device: the VM stops and keeps its state, and uses almost no CPU. adb commands to it fail until resume_device.

| Argument | Required | Type | Meaning |
|---|---|---|---|
| `device_id` | yes | string | Device id from list_devices, or the device's exact display name. |

### resume_device

Continue a paused device where it stopped.

| Argument | Required | Type | Meaning |
|---|---|---|---|
| `device_id` | yes | string | Device id from list_devices, or the device's exact display name. |

### open_window

Show a device in its own EmuFleet window on this computer, or the fleet wall when device_id is not given. A window that is open comes to the front.

| Argument | Required | Type | Meaning |
|---|---|---|---|
| `device_id` | no | string | Device id from list_devices, or the device's exact display name. |
| `start` | no | boolean | Start the device if it is stopped. Default false. |

### clone_device

Make a new device that is a copy of a stopped device, data included.

| Argument | Required | Type | Meaning |
|---|---|---|---|
| `device_id` | yes | string | Device id from list_devices, or the device's exact display name. |
| `name` | no | string | Name of the copy. A name is made when empty. |

### wipe_device

Erase a stopped device's data at its next start: apps, accounts and files. delete_snapshots also removes its named snapshots. Marked destructive.

| Argument | Required | Type | Meaning |
|---|---|---|---|
| `device_id` | yes | string | Device id from list_devices, or the device's exact display name. |
| `delete_snapshots` | no | boolean |  |

### delete_device

Delete a stopped device and all of its data. Cannot be undone. Marked destructive.

| Argument | Required | Type | Meaning |
|---|---|---|---|
| `device_id` | yes | string | Device id from list_devices, or the device's exact display name. |

## Images and profiles

### list_images

List the Android system images installed on this computer. Changes nothing.

No arguments.

### install_image

Download and install an Android system image, so create_device can use it. Returns at once; the download takes minutes. Call list_images until the package is there.

| Argument | Required | Type | Meaning |
|---|---|---|---|
| `package` | yes | string | SDK package id, such as system-images;android-35;google_apis;arm64-v8a. |

### list_device_profiles

List the hardware profiles a device can be created from. Changes nothing.

| Argument | Required | Type | Meaning |
|---|---|---|---|
| `query` | no | string | Keep only profiles whose id, brand or name contains this text. |

## Screen and input

### screenshot

Capture the screen of a running device. max_width scales the reply down; format jpeg makes it smaller still. Changes nothing.

| Argument | Required | Type | Meaning |
|---|---|---|---|
| `device_id` | yes | string | Device id from list_devices, or the device's exact display name. |
| `format` | no | `png`, `jpeg` | Default png. |
| `max_width` | no | integer, 64 or more | Scale the image down to this width, in proportion. |
| `quality` | no | integer, 1 to 100 | JPEG quality. Default 80. |
| `save_to_directory` | no | string | Also save the full-size PNG into this absolute host folder. Never overwrites a file. |

### tap

Touch the screen at one point. x and y are fractions of the screen width and height, from 0 to 1: x / width and y / height on a screenshot. hold_ms makes a long press.

| Argument | Required | Type | Meaning |
|---|---|---|---|
| `device_id` | yes | string | Device id from list_devices, or the device's exact display name. |
| `x` | yes | number, 0 to 1 | Fraction of the screen width, from the left. |
| `y` | yes | number, 0 to 1 | Fraction of the screen height, from the top. |
| `hold_ms` | no | integer, 0 to 10000 |  |

### swipe

Drag from one point to another. Points are fractions of the screen, from 0 to 1. A swipe up from y 0.8 to y 0.2 scrolls a list down.

| Argument | Required | Type | Meaning |
|---|---|---|---|
| `device_id` | yes | string | Device id from list_devices, or the device's exact display name. |
| `from_x` | yes | number, 0 to 1 | Start, fraction of the width. |
| `from_y` | yes | number, 0 to 1 | Start, fraction of the height. |
| `to_x` | yes | number, 0 to 1 | End, fraction of the width. |
| `to_y` | yes | number, 0 to 1 | End, fraction of the height. |
| `duration_ms` | no | integer, 0 to 10000 |  |

### type_text

Type text into the field that has focus. Tap the field first.

| Argument | Required | Type | Meaning |
|---|---|---|---|
| `device_id` | yes | string | Device id from list_devices, or the device's exact display name. |
| `text` | yes | string, 2000 characters at most |  |

### press_key

Press one Android key: HOME, BACK, ENTER, APP_SWITCH, VOLUME_UP, POWER, DEL, or any KEYCODE_ name or number.

| Argument | Required | Type | Meaning |
|---|---|---|---|
| `device_id` | yes | string | Device id from list_devices, or the device's exact display name. |
| `key` | yes | string | Key name such as HOME or KEYCODE_BACK, or a keycode number. |
| `long_press` | no | boolean |  |

### rotate

Turn the device to an orientation, or a quarter turn when none is given. The reply gives the sensor rotation and, in screen, what Android shows: kind follows, held (with shows and reason autoRotateOff or locked) or unread. Set auto_rotate to turn on auto-rotate in Android first.

| Argument | Required | Type | Meaning |
|---|---|---|---|
| `device_id` | yes | string | Device id from list_devices, or the device's exact display name. |
| `auto_rotate` | no | boolean | True: turn on auto-rotate in Android first, so the screen turns with the device. |
| `orientation` | no | `portrait`, `landscape`, `reversePortrait`, `reverseLandscape` |  |

### shake_device

Shake a running device: a short accelerometer burst that apps read as a shake. The accelerometer then goes back to its reading.

| Argument | Required | Type | Meaning |
|---|---|---|---|
| `device_id` | yes | string | Device id from list_devices, or the device's exact display name. |

### open_url

Open a URL or a deep link in a running device, as a tap on the link would: an android.intent.action.VIEW intent. Fails when no app on the device opens it.

| Argument | Required | Type | Meaning |
|---|---|---|---|
| `device_id` | yes | string | Device id from list_devices, or the device's exact display name. |
| `url` | yes | string | A link with a scheme, such as https://example.com or myapp://product/42. |

### start_recording

Record the screen to a video file on this computer. audio records sound too, through the emulator. Returns the recording with its id; call stop_recording with it.

| Argument | Required | Type | Meaning |
|---|---|---|---|
| `device_id` | yes | string | Device id from list_devices, or the device's exact display name. |
| `audio` | no | boolean |  |
| `directory` | no | string | Absolute folder for the file. The captures folder when empty. |
| `duration_seconds` | no | integer, 1 or more |  |

### stop_recording

Stop a recording and return it with the paths of its files.

| Argument | Required | Type | Meaning |
|---|---|---|---|
| `recording_id` | yes | string | Id from start_recording. |

## Apps and files

### install_apk

Install an APK, split APK set or app bundle from a path on this computer.

| Argument | Required | Type | Meaning |
|---|---|---|---|
| `device_id` | yes | string | Device id from list_devices, or the device's exact display name. |
| `path` | yes | string | Absolute path of the .apk, .apks, .xapk or .aab file on this computer. |
| `allow_downgrade` | no | boolean | Allow a lower version code. |
| `allow_test` | no | boolean | Allow a test-only (debug) APK. |
| `grant_permissions` | no | boolean | Grant every runtime permission. |
| `reinstall` | no | boolean | Replace an installed version. |

### list_apps

List the packages installed on a running device. Changes nothing.

| Argument | Required | Type | Meaning |
|---|---|---|---|
| `device_id` | yes | string | Device id from list_devices, or the device's exact display name. |
| `filter` | no | `all`, `third_party`, `system`, `disabled`, `enabled` | third_party: installed by a user or adb. Default all. |

### launch_app

Start an app at its launcher activity, or at component when given.

| Argument | Required | Type | Meaning |
|---|---|---|---|
| `device_id` | yes | string | Device id from list_devices, or the device's exact display name. |
| `package` | yes | string | Package name, such as com.android.settings. |
| `component` | no | string | Activity, such as .MainActivity. |

### uninstall_app

Remove an app and, unless keep_data is true, its data. Marked destructive.

| Argument | Required | Type | Meaning |
|---|---|---|---|
| `device_id` | yes | string | Device id from list_devices, or the device's exact display name. |
| `package` | yes | string | Package name, such as com.android.settings. |
| `keep_data` | no | boolean |  |

### push_file

Copy a file or folder from this computer to the device. A file on the device with the same path is replaced only when overwrite is true; otherwise the reply is {"status":"exists"} with its path.

| Argument | Required | Type | Meaning |
|---|---|---|---|
| `device_id` | yes | string | Device id from list_devices, or the device's exact display name. |
| `local_path` | yes | string | Absolute path on this computer. |
| `remote_path` | yes | string | Path on the device, such as /sdcard/Download/a.txt. |
| `overwrite` | no | boolean | Replace a file at the target path. Default false. |

### pull_file

Copy a file or folder from the device to this computer. A local file with the same path is replaced only when overwrite is true; otherwise the reply is {"status":"exists"} with its path.

| Argument | Required | Type | Meaning |
|---|---|---|---|
| `device_id` | yes | string | Device id from list_devices, or the device's exact display name. |
| `remote_path` | yes | string | Path on the device. |
| `local_path` | yes | string | Absolute path on this computer. |
| `overwrite` | no | boolean | Replace a file at the target path. Default false. |

### import_media

Copy host files to a running device. Photos and videos go to Pictures, Movies or DCIM/Camera and show in the gallery at once; other files go to Download. APKs and folders are skipped. Returns where each file went.

| Argument | Required | Type | Meaning |
|---|---|---|---|
| `device_id` | yes | string | Device id from list_devices, or the device's exact display name. |
| `paths` | yes | array of strings | Absolute host paths of files. |

## Shell and logs

### shell

Run a command with the device's sh (adb shell). Output is cut at 64 KiB per stream. Marked destructive.

| Argument | Required | Type | Meaning |
|---|---|---|---|
| `device_id` | yes | string | Device id from list_devices, or the device's exact display name. |
| `command` | yes | string | Command line for the device's sh, such as: getprop ro.build.version.release |
| `timeout_seconds` | no | integer, 1 to 120 | Deadline. Default 30. |

### logcat_tail

Return the last lines of the device's log. Changes nothing.

| Argument | Required | Type | Meaning |
|---|---|---|---|
| `device_id` | yes | string | Device id from list_devices, or the device's exact display name. |
| `lines` | no | integer, 1 to 5000 | Default 200. |

## Hardware

### battery

Read the battery, or change it: level in percent, charger on or off, status and health. With only device_id, nothing changes.

| Argument | Required | Type | Meaning |
|---|---|---|---|
| `device_id` | yes | string | Device id from list_devices, or the device's exact display name. |
| `charger` | no | boolean | True: on the charger. |
| `health` | no | `unknown`, `good`, `overheat`, `dead`, `overvoltage`, `failure` |  |
| `level` | no | integer, 0 to 100 |  |
| `status` | no | `unknown`, `charging`, `discharging`, `not-charging`, `full` |  |

### list_sensors

List the device's sensors with their current values. Changes nothing.

| Argument | Required | Type | Meaning |
|---|---|---|---|
| `device_id` | yes | string | Device id from list_devices, or the device's exact display name. |

### set_sensor

Set one sensor's values, such as acceleration x y z in m/s². Names come from list_sensors.

| Argument | Required | Type | Meaning |
|---|---|---|---|
| `device_id` | yes | string | Device id from list_devices, or the device's exact display name. |
| `name` | yes | string | Sensor name from list_sensors, such as acceleration. |
| `values` | yes | array of numbers |  |

### set_location

Set the device's GPS position.

| Argument | Required | Type | Meaning |
|---|---|---|---|
| `device_id` | yes | string | Device id from list_devices, or the device's exact display name. |
| `latitude` | yes | number, -90 to 90 |  |
| `longitude` | yes | number, -180 to 180 |  |
| `altitude` | no | number | Meters. |

### set_network

Shape the device's cellular link: speed and delay, each a profile name or exact values.

| Argument | Required | Type | Meaning |
|---|---|---|---|
| `device_id` | yes | string | Device id from list_devices, or the device's exact display name. |
| `delay` | no | string, one of the values in the schema, or object with `max_ms` and `min_ms` |  |
| `speed` | no | string, one of the values in the schema, or object with `down_kbits` and `up_kbits` |  |

### set_eco_mode

Turn eco mode on or off. With eco mode on, a running device that no EmuFleet window shows gets a low process priority after 5 seconds, and its normal priority back when a window shows it.

| Argument | Required | Type | Meaning |
|---|---|---|---|
| `on` | yes | boolean |  |

## Snapshots

### list_snapshots

List the device's saved snapshots. Changes nothing.

| Argument | Required | Type | Meaning |
|---|---|---|---|
| `device_id` | yes | string | Device id from list_devices, or the device's exact display name. |

### save_snapshot

Save the running device's state as a named snapshot. Replaces a snapshot with the same name. Marked destructive.

| Argument | Required | Type | Meaning |
|---|---|---|---|
| `device_id` | yes | string | Device id from list_devices, or the device's exact display name. |
| `name` | yes | string | Snapshot name. |

### load_snapshot

Restore the running device to a named snapshot. Its current state is lost. Marked destructive.

| Argument | Required | Type | Meaning |
|---|---|---|---|
| `device_id` | yes | string | Device id from list_devices, or the device's exact display name. |
| `name` | yes | string | Snapshot name. |

### delete_snapshot

Delete one named snapshot of a device. Marked destructive.

| Argument | Required | Type | Meaning |
|---|---|---|---|
| `device_id` | yes | string | Device id from list_devices, or the device's exact display name. |
| `name` | yes | string | Snapshot name from list_snapshots. |

## Network

### add_port_forward

Forward a TCP port on 127.0.0.1 of this computer to a port on the device. host_port 0 picks a free port; the reply names it.

| Argument | Required | Type | Meaning |
|---|---|---|---|
| `device_id` | yes | string | Device id from list_devices, or the device's exact display name. |
| `host_port` | yes | integer, 0 to 65535 |  |
| `guest_port` | yes | integer, 1 to 65535 |  |

### list_routes

List the saved proxies and VPNs, and which device uses which route. Passwords and keys are never returned. Changes nothing.

No arguments.

### add_proxy

Save a proxy. Give a link (a proxy line or a share link), or protocol, host and port.

| Argument | Required | Type | Meaning |
|---|---|---|---|
| `cipher` | no | string | Shadowsocks cipher, such as chacha20-ietf-poly1305. |
| `host` | no | string |  |
| `link` | no | string | A line such as host:port:user:pass, or a link such as socks5://user:pass@host:1080, ss://..., vless://..., vmess://... or trojan://.... |
| `name` | no | string | Display name. Default: the link name, else host:port. |
| `password` | no | string |  |
| `port` | no | integer, 1 to 65535 |  |
| `protocol` | no | `http`, `https`, `socks4`, `socks5`, `shadowsocks`, `vless`, `vmess`, `trojan` |  |
| `tags` | no | array of strings |  |
| `username` | no | string |  |

### import_routes

Save every valid route in a text: proxy lines, share links, a JSON export or WireGuard configs. Routes that are already saved are skipped.

| Argument | Required | Type | Meaning |
|---|---|---|---|
| `text` | yes | string | One proxy or link per line, a JSON export, or one or more WireGuard .conf texts. |
| `default_protocol` | no | `http`, `https`, `socks4`, `socks5`, `shadowsocks`, `vless`, `vmess`, `trojan` |  |

### check_route

Send one HTTPS request and one encrypted DNS handshake through a route. Returns the exit address, country, latency and whether encrypted DNS works.

| Argument | Required | Type | Meaning |
|---|---|---|---|
| `route_id` | yes | string | Route id from list_routes. |

### assign_route

Send a device's traffic through a route. A running device changes at once. Leave out route_id, or pass null, to send the device direct.

| Argument | Required | Type | Meaning |
|---|---|---|---|
| `device_id` | yes | string | Device id from list_devices, or the device's exact display name. |
| `route_id` | no | string or null | Route id from list_routes. Null or left out: direct. |

### get_device_route

What a device's route does now: the route id, its state, what goes through it and what goes direct (tcp, dns, udp), the last error, and the bytes carried. Changes nothing.

| Argument | Required | Type | Meaning |
|---|---|---|---|
| `device_id` | yes | string | Device id from list_devices, or the device's exact display name. |

### delete_route

Delete a saved route. Refused while a device uses it. Marked destructive.

| Argument | Required | Type | Meaning |
|---|---|---|---|
| `route_id` | yes | string | Route id from list_routes. |

## Macros

### list_macros

List the saved macros: id, name, shortcut and number of steps. Changes nothing.

No arguments.

### get_macro

One macro with all its steps. Changes nothing.

| Argument | Required | Type | Meaning |
|---|---|---|---|
| `macro_id` | yes | string | Macro id from list_macros, or the macro's exact name. |

### create_macro

Save a new macro from steps. Each step waits delayMs, then does its action. Example step: {"kind": "tap", "x": 0.5, "y": 0.9, "delayMs": 500}.

| Argument | Required | Type | Meaning |
|---|---|---|---|
| `name` | yes | string, 100 characters at most |  |
| `steps` | yes | array of objects |  |
| `shortcut` | no | string | A key combination such as Ctrl+Shift+1 that plays it on the focused device. |

### run_macro

Play a macro on devices, a sync group, or every running device. Give one of device_ids, sync_group_id or all_running. It plays once unless repeat, until_stopped or duration_ms is given. Returns the run at once; call macro_status for progress.

| Argument | Required | Type | Meaning |
|---|---|---|---|
| `macro_id` | yes | string | Macro id from list_macros, or the macro's exact name. |
| `all_running` | no | boolean |  |
| `device_ids` | no | array of strings | Device ids or exact display names. |
| `duration_ms` | no | integer, 1 or more | Start loops until this much time has gone. |
| `gap_ms` | no | integer, 0 or more | Pause between loops. |
| `repeat` | no | integer, 1 to 100000 |  |
| `speed` | no | number, 0.25 to 4.0 |  |
| `sync_group_id` | no | string |  |
| `until_stopped` | no | boolean |  |

### macro_status

The runs, newest first, with the state, loop and step of each device, and the recordings in progress. With run_id, that run only. Changes nothing.

| Argument | Required | Type | Meaning |
|---|---|---|---|
| `run_id` | no | string |  |

### stop_macro

Stop playback. With run_id, that run. With device_ids, what plays there. With neither, every run.

| Argument | Required | Type | Meaning |
|---|---|---|---|
| `device_ids` | no | array of strings | Device ids or exact display names. |
| `run_id` | no | string |  |

### delete_macro

Delete a saved macro. Marked destructive.

| Argument | Required | Type | Meaning |
|---|---|---|---|
| `macro_id` | yes | string | Macro id from list_macros, or the macro's exact name. |
