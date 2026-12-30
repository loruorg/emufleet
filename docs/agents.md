# EmuFleet for coding agents

EmuFleet runs Android emulators on this computer. This guide takes you from no
install to a device that you control. `emufleet instructions` prints the same
text.

A person does three things: they accept Google's Android SDK license, give an
administrator password if the system asks for one, and restart an AI client
after you add a server to it. You can do the rest. No command asks a question.

## Install

```sh
brew tap loruorg/tap && brew trust loruorg/tap && brew install --cask loruorg/tap/emufleet   # macOS
scoop bucket add loruorg https://github.com/loruorg/scoop-bucket; scoop install loruorg/emufleet   # Windows x64
```

Linux x64: install the deb or the rpm from
`https://emufleet.com/download/linux-x64-deb` or `linux-x64-rpm`. There is no
build for Linux on ARM or Windows on ARM, and the app needs a desktop session.

When `emufleet` is not on the PATH, use the full path of the console binary:

| System | Path |
|---|---|
| macOS | `/Applications/EmuFleet.app/Contents/MacOS/emufleet-mcp` |
| Windows | `%LOCALAPPDATA%\EmuFleet\emufleet-mcp.exe` |
| Linux | `/usr/bin/emufleet-mcp` |

On Windows, use `emufleet-mcp` and not `EmuFleet.exe`: the app has no console.

## Set up

```sh
emufleet check                      # what is missing, each part with its command
emufleet setup --accept-licenses    # 1 to 2 GB: emulator, system image, first device
emufleet api on                     # local HTTP API and MCP server on 127.0.0.1
```

Ask the user before `--accept-licenses`. Setup takes minutes, prints its
progress to stderr, and continues where it stopped when you run it again. All
three open the EmuFleet window or use the one that is open.

## Control a device

`emufleet call <tool> '<json>'` runs a tool and prints JSON. `device_id` takes
the id or the exact display name.

```sh
emufleet call list_devices
emufleet call start_device  '{"device_id": "Pixel 10"}'
emufleet call wait_for_boot '{"device_id": "Pixel 10"}'
emufleet call install_apk   '{"device_id": "Pixel 10", "path": "/absolute/path/app.apk"}'
emufleet call launch_app    '{"device_id": "Pixel 10", "package": "com.example.app"}'
emufleet call screenshot    '{"device_id": "Pixel 10", "max_width": 540}'
emufleet call tap           '{"device_id": "Pixel 10", "x": 0.5, "y": 0.9}'
emufleet call logcat_tail   '{"device_id": "Pixel 10", "lines": 100}'
emufleet call stop_device   '{"device_id": "Pixel 10"}'
```

- `tap` and `swipe` take fractions of the screen from 0 to 1. For a point on a
  screenshot, divide x by its width and y by its height.
- `call screenshot` saves a PNG in the current folder and prints its path. Read
  the file to see the screen.
- After an action, take a screenshot or read `logcat_tail` before the next one.
- `emufleet tools` lists the 60 tools, and `emufleet tools tap` shows the
  arguments of one.
- For the arguments from a file, use `-`: `emufleet call create_macro - < macro.json`.

Exit code 0 is success, 1 is a failure with the reason on stderr, and 2 is a
wrong command line.

## Use MCP

```sh
emufleet connect                # the 31 clients and which have EmuFleet
emufleet connect claude-code    # add it, and turn on the API
```

The user then restarts the client. The tools have the same names as in `call`.
For another client, add the command `emufleet-mcp` with no arguments as a stdio
server.

## Use HTTP

`emufleet api status` prints the address and the token file. The same call as
above:

```sh
curl -s -H "Authorization: Bearer $(cat "$TOKEN_FILE")" \
  -d '{"device_id": "Pixel 10", "x": 0.5, "y": 0.9}' http://127.0.0.1:47321/v1/tools/tap
```

Do not print the token or put it in a file of the project.

## When something fails

| Message | Do this |
|---|---|
| The local API is off | `emufleet api on` |
| The Android emulator is not installed yet | `emufleet setup --accept-licenses`, after the user agrees |
| EmuFleet did not answer | Open the app. Connect shows why the API did not start |
| Another program answers on the port | `emufleet api on --port 47400` |
| No device has the id or name | `emufleet call list_devices` |
| The device is not ready for adb | `emufleet call wait_for_boot '{"device_id": "..."}'` |

## More

EmuFleet is free, with no account and no paid plan: https://emufleet.com/pricing.md

- Every tool: https://emufleet.com/docs/tools.md
- HTTP API: https://emufleet.com/docs/api.md
- MCP server: https://emufleet.com/docs/mcp.md
