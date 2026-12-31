# Tool reference

EmuFleet has 71 tools. An MCP client calls one with `tools/call`, and a script
calls the same one with `POST /v1/tools/{name}` and the arguments as JSON:

```sh
curl -s -H "Authorization: Bearer $(cat "$TOKEN_FILE")" \
  -d '{"device_id": "Pixel 10", "x": 0.5, "y": 0.9}' \
  http://127.0.0.1:47321/v1/tools/tap
```

`device_id` takes a device id or the exact display name. A tool refuses an
argument that it does not have. [openapi.json](openapi.json) has the full JSON
Schema of each tool, and [HTTP API](api.md) the limits.

## Android apps on this computer

### list_computer_apps

List the Android apps that run as programs of this computer, without an emulator: id, name, package, version, state, options and the last failure. ready is false until set_up_computer_apps has run. list_apps lists the packages on an emulator instead. Changes nothing.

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
| `device_id` | string or null. Open the app on this emulator, by its id from list_devices or its name. null opens it on this computer. |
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

## Devices

### list_devices

List every emulator EmuFleet manages, with its id, name, status, API level and console port. Changes nothing.

No arguments.

### get_device

Get one device record. Changes nothing.

| Argument | Type and meaning |
|---|---|
| `device_id` | string, required. Device id from list_devices, or the device's exact display name. |

### create_device

Create a device from a hardware profile (list_device_profiles) and an installed system image (list_images).

| Argument | Type and meaning |
|---|---|
| `profile_id` | string, required. Profile id from list_device_profiles. |
| `image` | string, required. Installed image package id from list_images, such as system-images;android-35;google_apis;arm64-v8a. |
| `name` | string. Display name. Default: the profile's name. |

### start_device

Start a device. One that runs or boots already stays as it is. Returns when the emulator process is launched; the device then boots, which takes from seconds to minutes. Call wait_for_boot next. No window opens: open_window shows the device on this computer.

| Argument | Type and meaning |
|---|---|
| `device_id` | string, required. Device id from list_devices, or the device's exact display name. |
| `headless` | boolean. Run without Google's emulator window. Default true. |

### wait_for_boot

Wait until a started device has finished its boot. Returns the device record when its status is "running", or fails when it stops, fails or the time runs out. Changes nothing.

| Argument | Type and meaning |
|---|---|
| `device_id` | string, required. Device id from list_devices, or the device's exact display name. |
| `timeout_seconds` | integer, 1 to 600. Default 180. A computer with few cores needs more. |

### stop_device

Stop a running device.

| Argument | Type and meaning |
|---|---|
| `device_id` | string, required. Device id from list_devices, or the device's exact display name. |

### restart_device

Restart the Android system of a running device. The device keeps its record, its live screen and its route. Its status goes to "booting", then "running". Poll get_device until status is "running".

| Argument | Type and meaning |
|---|---|
| `device_id` | string, required. Device id from list_devices, or the device's exact display name. |

### pause_device

Freeze a running device: the VM stops and keeps its state, and uses almost no CPU. adb commands to it fail until resume_device.

| Argument | Type and meaning |
|---|---|
| `device_id` | string, required. Device id from list_devices, or the device's exact display name. |

### resume_device

Continue a paused device where it stopped.

| Argument | Type and meaning |
|---|---|
| `device_id` | string, required. Device id from list_devices, or the device's exact display name. |

### open_window

Show a device in its own EmuFleet window on this computer, or the fleet wall when device_id is not given. A window that is open comes to the front.

| Argument | Type and meaning |
|---|---|
| `device_id` | string. Device id from list_devices, or the device's exact display name. |
| `start` | boolean. Start the device if it is stopped. Default false. |

### clone_device

Make a new device that is a copy of a stopped device, data included.

| Argument | Type and meaning |
|---|---|
| `device_id` | string, required. Device id from list_devices, or the device's exact display name. |
| `name` | string. Name of the copy. A name is made when empty. |

### wipe_device

Erase a stopped device's data at its next start: apps, accounts and files. delete_snapshots also removes its named snapshots. Marked destructive.

| Argument | Type and meaning |
|---|---|
| `device_id` | string, required. Device id from list_devices, or the device's exact display name. |
| `delete_snapshots` | boolean. |

### delete_device

Delete a stopped device and all of its data. Cannot be undone. Marked destructive.

| Argument | Type and meaning |
|---|---|
| `device_id` | string, required. Device id from list_devices, or the device's exact display name. |

## Images and profiles

### list_images

List the Android system images installed on this computer. Changes nothing.

No arguments.

### install_image

Download and install an Android system image, so create_device can use it. Returns at once; the download takes minutes. Call list_images until the package is there.

| Argument | Type and meaning |
|---|---|
| `package` | string, required. SDK package id, such as system-images;android-35;google_apis;arm64-v8a. |

### list_device_profiles

List the hardware profiles a device can be created from. Changes nothing.

| Argument | Type and meaning |
|---|---|
| `query` | string. Keep only profiles whose id, brand or name contains this text. |

## Screen and input

### screenshot

Capture the screen of a running device. max_width scales the reply down; format jpeg makes it smaller still. Changes nothing.

| Argument | Type and meaning |
|---|---|
| `device_id` | string, required. Device id from list_devices, or the device's exact display name. |
| `format` | `png`, `jpeg`. Default png. |
| `max_width` | integer, 64 or more. Scale the image down to this width, in proportion. |
| `quality` | integer, 1 to 100. JPEG quality. Default 80. |
| `save_to_directory` | string. Also save the full-size PNG into this absolute host folder. Never overwrites a file. |

### tap

Touch an element by its text, or one point by x and y. With text, the element in the window in front that shows it is tapped, and an error lists the texts that are there. x and y are fractions of the screen width and height, from 0 to 1: x / width and y / height on a screenshot. hold_ms makes a long press.

| Argument | Type and meaning |
|---|---|
| `device_id` | string, required. Device id from list_devices, or the device's exact display name. |
| `hold_ms` | integer, 0 to 10000. |
| `text` | string. The text of the element, or a part of it that no other element has. Not with x and y. |
| `x` | number, 0 to 1. Fraction of the screen width, from the left. |
| `y` | number, 0 to 1. Fraction of the screen height, from the top. |

### swipe

Drag from one point to another. Points are fractions of the screen, from 0 to 1. A swipe up from y 0.8 to y 0.2 scrolls a list down.

| Argument | Type and meaning |
|---|---|
| `device_id` | string, required. Device id from list_devices, or the device's exact display name. |
| `from_x` | number, 0 to 1, required. Start, fraction of the width. |
| `from_y` | number, 0 to 1, required. Start, fraction of the height. |
| `to_x` | number, 0 to 1, required. End, fraction of the width. |
| `to_y` | number, 0 to 1, required. End, fraction of the height. |
| `duration_ms` | integer, 0 to 10000. |

### type_text

Type text into the field that has focus. Tap the field first.

| Argument | Type and meaning |
|---|---|
| `device_id` | string, required. Device id from list_devices, or the device's exact display name. |
| `text` | string, 2000 characters at most, required. |

### press_key

Press one Android key: HOME, BACK, ENTER, APP_SWITCH, VOLUME_UP, POWER, DEL, or any KEYCODE_ name or number.

| Argument | Type and meaning |
|---|---|
| `device_id` | string, required. Device id from list_devices, or the device's exact display name. |
| `key` | string, required. Key name such as HOME or KEYCODE_BACK, or a keycode number. |
| `long_press` | boolean. |

### rotate

Turn the device to an orientation, or a quarter turn when none is given. The reply gives the sensor rotation and, in screen, what Android shows: kind follows, held (with shows and reason autoRotateOff or locked) or unread. Set auto_rotate to turn on auto-rotate in Android first.

| Argument | Type and meaning |
|---|---|
| `device_id` | string, required. Device id from list_devices, or the device's exact display name. |
| `auto_rotate` | boolean. True: turn on auto-rotate in Android first, so the screen turns with the device. |
| `orientation` | `portrait`, `landscape`, `reversePortrait`, `reverseLandscape`. |

### shake_device

Shake a running device: a short accelerometer burst that apps read as a shake. The accelerometer then goes back to its reading.

| Argument | Type and meaning |
|---|---|
| `device_id` | string, required. Device id from list_devices, or the device's exact display name. |

### open_url

Open a URL or a deep link in a running device, as a tap on the link would: an android.intent.action.VIEW intent. Fails when no app on the device opens it.

| Argument | Type and meaning |
|---|---|
| `device_id` | string, required. Device id from list_devices, or the device's exact display name. |
| `url` | string, required. A link with a scheme, such as https://example.com or myapp://product/42. |

### start_recording

Record the screen to a video file on this computer. audio records sound too, through the emulator. Returns the recording with its id; call stop_recording with it.

| Argument | Type and meaning |
|---|---|
| `device_id` | string, required. Device id from list_devices, or the device's exact display name. |
| `audio` | boolean. |
| `directory` | string. Absolute folder for the file. The captures folder when empty. |
| `duration_seconds` | integer, 1 or more. |

### stop_recording

Stop a recording and return it with the paths of its files.

| Argument | Type and meaning |
|---|---|
| `recording_id` | string, required. Id from start_recording. |

## Apps and files

### install_apk

Install an APK, split APK set or app bundle from a path on this computer.

| Argument | Type and meaning |
|---|---|
| `device_id` | string, required. Device id from list_devices, or the device's exact display name. |
| `path` | string, required. Absolute path of the .apk, .apks, .xapk or .apkm file on this computer. |
| `allow_downgrade` | boolean. Allow a lower version code. |
| `allow_test` | boolean. Allow a test-only (debug) APK. |
| `grant_permissions` | boolean. Grant every runtime permission. |
| `reinstall` | boolean. Replace an installed version. |

### list_apps

List the packages installed on a running device. Changes nothing.

| Argument | Type and meaning |
|---|---|
| `device_id` | string, required. Device id from list_devices, or the device's exact display name. |
| `filter` | `all`, `third_party`, `system`, `disabled`, `enabled`. third_party: installed by a user or adb. Default all. |

### launch_app

Start an app at its launcher activity, or at component when given.

| Argument | Type and meaning |
|---|---|
| `device_id` | string, required. Device id from list_devices, or the device's exact display name. |
| `package` | string, required. Package name, such as com.android.settings. |
| `component` | string. Activity, such as .MainActivity. |

### uninstall_app

Remove an app and, unless keep_data is true, its data. Marked destructive.

| Argument | Type and meaning |
|---|---|
| `device_id` | string, required. Device id from list_devices, or the device's exact display name. |
| `package` | string, required. Package name, such as com.android.settings. |
| `keep_data` | boolean. |

### push_file

Copy a file or folder from this computer to the device. A file on the device with the same path is replaced only when overwrite is true; otherwise the reply is {"status":"exists"} with its path.

| Argument | Type and meaning |
|---|---|
| `device_id` | string, required. Device id from list_devices, or the device's exact display name. |
| `local_path` | string, required. Absolute path on this computer. |
| `remote_path` | string, required. Path on the device, such as /sdcard/Download/a.txt. |
| `overwrite` | boolean. Replace a file at the target path. Default false. |

### pull_file

Copy a file or folder from the device to this computer. A local file with the same path is replaced only when overwrite is true; otherwise the reply is {"status":"exists"} with its path.

| Argument | Type and meaning |
|---|---|
| `device_id` | string, required. Device id from list_devices, or the device's exact display name. |
| `remote_path` | string, required. Path on the device. |
| `local_path` | string, required. Absolute path on this computer. |
| `overwrite` | boolean. Replace a file at the target path. Default false. |

### import_media

Copy host files to a running device. Photos and videos go to Pictures, Movies or DCIM/Camera and show in the gallery at once; other files go to Download. APKs and folders are skipped. Returns where each file went.

| Argument | Type and meaning |
|---|---|
| `device_id` | string, required. Device id from list_devices, or the device's exact display name. |
| `paths` | array of strings, required. Absolute host paths of files. |

### set_folder

Give a device a folder of this computer. In Android it is /sdcard/Computer, and while the device runs, new, changed and deleted files go both ways within seconds. A file deleted in Android goes to this computer's trash. path null takes the folder away and deletes nothing. Without path, returns the folder and its state.

| Argument | Type and meaning |
|---|---|
| `device_id` | string, required. Device id from list_devices, or the device's exact display name. |
| `confirm` | boolean. Yes to what the message asks: copy a very large folder, or copy the files back after the folder became empty. |
| `delete_in_android` | boolean. The folder is empty on purpose: delete its files in Android too. |
| `path` | string or null. Absolute path of a folder, or null for no folder. |

## Shell and logs

### shell

Run a command with the device's sh (adb shell). Output is cut at 64 KiB per stream. Marked destructive.

| Argument | Type and meaning |
|---|---|
| `device_id` | string, required. Device id from list_devices, or the device's exact display name. |
| `command` | string, required. Command line for the device's sh, such as: getprop ro.build.version.release |
| `timeout_seconds` | integer, 1 to 120. Deadline. Default 30. |

### logcat_tail

Return the last lines of the device's log. Changes nothing.

| Argument | Type and meaning |
|---|---|
| `device_id` | string, required. Device id from list_devices, or the device's exact display name. |
| `lines` | integer, 1 to 5000. Default 200. |

## Hardware

### battery

Read the battery, or change it: level in percent, charger on or off, status and health. With only device_id, nothing changes.

| Argument | Type and meaning |
|---|---|
| `device_id` | string, required. Device id from list_devices, or the device's exact display name. |
| `charger` | boolean. True: on the charger. |
| `health` | `unknown`, `good`, `overheat`, `dead`, `overvoltage`, `failure`. |
| `level` | integer, 0 to 100. |
| `status` | `unknown`, `charging`, `discharging`, `not-charging`, `full`. |

### list_sensors

List the device's sensors with their current values. Changes nothing.

| Argument | Type and meaning |
|---|---|
| `device_id` | string, required. Device id from list_devices, or the device's exact display name. |

### set_sensor

Set one sensor's values, such as acceleration x y z in m/s². Names come from list_sensors.

| Argument | Type and meaning |
|---|---|
| `device_id` | string, required. Device id from list_devices, or the device's exact display name. |
| `name` | string, required. Sensor name from list_sensors, such as acceleration. |
| `values` | array of numbers, required. |

### set_location

Set the device's GPS position.

| Argument | Type and meaning |
|---|---|
| `device_id` | string, required. Device id from list_devices, or the device's exact display name. |
| `latitude` | number, -90 to 90, required. |
| `longitude` | number, -180 to 180, required. |
| `altitude` | number. Meters. |

### set_network

Shape the device's cellular link: speed and delay, each a profile name or exact values.

| Argument | Type and meaning |
|---|---|
| `device_id` | string, required. Device id from list_devices, or the device's exact display name. |
| `delay` | string, one of the values in the schema, or object with `max_ms` and `min_ms`. |
| `speed` | string, one of the values in the schema, or object with `down_kbits` and `up_kbits`. |

### set_eco_mode

Turn eco mode on or off. With eco mode on, a running device that no EmuFleet window shows gets a low process priority after 5 seconds, and its normal priority back when a window shows it.

| Argument | Type and meaning |
|---|---|
| `on` | boolean, required. |

## Snapshots

### list_snapshots

List the device's saved snapshots. Changes nothing.

| Argument | Type and meaning |
|---|---|
| `device_id` | string, required. Device id from list_devices, or the device's exact display name. |

### save_snapshot

Save the running device's state as a named snapshot. Replaces a snapshot with the same name. Marked destructive.

| Argument | Type and meaning |
|---|---|
| `device_id` | string, required. Device id from list_devices, or the device's exact display name. |
| `name` | string, required. Snapshot name. |

### load_snapshot

Restore the running device to a named snapshot. Its current state is lost. Marked destructive.

| Argument | Type and meaning |
|---|---|
| `device_id` | string, required. Device id from list_devices, or the device's exact display name. |
| `name` | string, required. Snapshot name. |

### delete_snapshot

Delete one named snapshot of a device. Marked destructive.

| Argument | Type and meaning |
|---|---|
| `device_id` | string, required. Device id from list_devices, or the device's exact display name. |
| `name` | string, required. Snapshot name from list_snapshots. |

## Network

### add_port_forward

Forward a TCP port on 127.0.0.1 of this computer to a port on the device. host_port 0 picks a free port; the reply names it.

| Argument | Type and meaning |
|---|---|
| `device_id` | string, required. Device id from list_devices, or the device's exact display name. |
| `host_port` | integer, 0 to 65535, required. |
| `guest_port` | integer, 1 to 65535, required. |

### list_routes

List the saved proxies and VPNs, and which device uses which route. Passwords and keys are never returned. Changes nothing.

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

Send one HTTPS request and one encrypted DNS handshake through a route. Returns the exit address, country, latency and whether encrypted DNS works.

| Argument | Type and meaning |
|---|---|
| `route_id` | string, required. Route id from list_routes. |

### assign_route

Send a device's traffic through a route. A running device changes at once. Leave out route_id, or pass null, to send the device direct.

| Argument | Type and meaning |
|---|---|
| `device_id` | string, required. Device id from list_devices, or the device's exact display name. |
| `route_id` | string or null. Route id from list_routes. Null or left out: direct. |

### get_device_route

What a device's route does now: the route id, its state, what goes through it and what goes direct (tcp, dns, udp), the last error, and the bytes carried. Changes nothing.

| Argument | Type and meaning |
|---|---|
| `device_id` | string, required. Device id from list_devices, or the device's exact display name. |

### delete_route

Delete a saved route. Refused while a device uses it. Marked destructive.

| Argument | Type and meaning |
|---|---|
| `route_id` | string, required. Route id from list_routes. |

## Macros

### list_macros

List the saved macros: id, name, shortcut and number of steps. Changes nothing.

No arguments.

### get_macro

One macro with all its steps. Changes nothing.

| Argument | Type and meaning |
|---|---|
| `macro_id` | string, required. Macro id from list_macros, or the macro's exact name. |

### create_macro

Save a new macro from steps. Each step waits delayMs, then does its action. Example step: {"kind": "tap", "x": 0.5, "y": 0.9, "delayMs": 500}.

| Argument | Type and meaning |
|---|---|
| `name` | string, 100 characters at most, required. |
| `steps` | array of objects, required. |
| `shortcut` | string. A key combination such as Ctrl+Shift+1 that plays it on the focused device. |

### run_macro

Play a macro on devices, a sync group, or every running device. Give one of device_ids, sync_group_id or all_running. It plays once unless repeat, until_stopped or duration_ms is given. Returns the run at once; call macro_status for progress.

| Argument | Type and meaning |
|---|---|
| `macro_id` | string, required. Macro id from list_macros, or the macro's exact name. |
| `all_running` | boolean. |
| `device_ids` | array of strings. Device ids or exact display names. |
| `duration_ms` | integer, 1 or more. Start loops until this much time has gone. |
| `gap_ms` | integer, 0 or more. Pause between loops. |
| `repeat` | integer, 1 to 100000. |
| `speed` | number, 0.25 to 4.0. |
| `sync_group_id` | string. |
| `until_stopped` | boolean. |

### macro_status

The runs, newest first, with the state, loop and step of each device, and the recordings in progress. With run_id, that run only. Changes nothing.

| Argument | Type and meaning |
|---|---|
| `run_id` | string. |

### stop_macro

Stop playback. With run_id, that run. With device_ids, what plays there. With neither, every run.

| Argument | Type and meaning |
|---|---|
| `device_ids` | array of strings. Device ids or exact display names. |
| `run_id` | string. |

### delete_macro

Delete a saved macro. Marked destructive.

| Argument | Type and meaning |
|---|---|
| `macro_id` | string, required. Macro id from list_macros, or the macro's exact name. |
