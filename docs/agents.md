# EmuFleet for coding agents

EmuFleet runs Android emulators on this computer. This guide takes you from no
install to a device that you control. `emufleet instructions` prints the same
text.

A person does three things: they accept Google's Android SDK license, give an
administrator password if the system asks for one, and restart an AI client
after you add a server to it. You can do the rest. No command asks a question.

## Install

macOS:

```sh
brew tap loruorg/tap && brew trust loruorg/tap && brew install --cask loruorg/tap/emufleet
```

Windows x64:

```powershell
scoop bucket add loruorg https://github.com/loruorg/scoop-bucket
scoop install loruorg/emufleet
```

Linux x64, with Debian or Ubuntu:

```sh
curl -fL -o emufleet.deb https://emufleet.com/download/linux-x64-deb
sudo apt install ./emufleet.deb
```

`https://emufleet.com/download/linux-x64-rpm` is the package for Fedora. There
is no build for Linux on ARM or Windows on ARM. A machine without a screen needs
a [virtual one](#a-machine-without-a-screen).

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
emufleet setup --accept-licenses    # about 2.2 GB: emulator, system image, first device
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
emufleet call screenshot    '{"device_id": "Pixel 10"}'
emufleet call tap           '{"device_id": "Pixel 10", "x": 0.5, "y": 0.9}'
emufleet call logcat_tail   '{"device_id": "Pixel 10", "lines": 100}'
emufleet call stop_device   '{"device_id": "Pixel 10"}'
```

- `tap` and `swipe` take fractions of the screen from 0 to 1. For a point on a
  screenshot, divide x by its width and y by its height.
- `call screenshot` saves a PNG in the current folder and prints its path. Read
  the file to see the screen.
- After an action, take a screenshot or read `logcat_tail` before the next one.
- `emufleet tools` lists the 70 tools, and `emufleet tools tap` shows the
  arguments of one.
- `-` reads the arguments from stdin: `emufleet call create_macro - < macro.json`.
  PowerShell needs this form, because it can drop the quotes of an argument:
  `'{"device_id": "Pixel 10"}' | emufleet call start_device -`.

Exit code 0 is success, 1 is a failure with the reason on stderr, and 2 is a
wrong command line.

### Tap a button by its text

`uiautomator` writes the texts on the screen and their places:

```sh
emufleet call shell '{"device_id": "Pixel 10", "command": "uiautomator dump /sdcard/ui.xml > /dev/null && cat /sdcard/ui.xml"}'
```

In `stdout`, each element has a `text` and `bounds="[left,top][right,bottom]"`
in pixels. The first `bounds` is the full screen. Tap the middle of the element
you want: `x` is `(left + right) / 2 / screen width`, and `y` is
`(top + bottom) / 2 / screen height`.

## A machine without a screen

The app needs a display. On a Linux server or a CI machine with KVM, start a
virtual one first, in the shell that runs `emufleet`:

```sh
sudo apt install xvfb
Xvfb :99 -screen 0 1280x800x24 &
export DISPLAY=:99
```

In GitHub Actions, the step `uses: loruorg/setup-emufleet@v1` with the input
`accept-android-licenses: true` installs EmuFleet and starts a device.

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
