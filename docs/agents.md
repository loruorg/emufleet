# EmuFleet for coding agents

EmuFleet runs Android apps on this computer, each in a window of its own. This
guide takes you from no install to an app that you control.
`emufleet instructions` prints the same text.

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
sudo apt update && sudo apt install -y ./emufleet.deb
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
emufleet setup --accept-licenses    # the Android files from Google, about 700 MB, once
emufleet api on                     # local HTTP API and MCP server on 127.0.0.1
```

Ask the user before `--accept-licenses`: it accepts Google's Android SDK
license. Setup prints its progress to stderr, and continues where it stopped
when you run it again. `setup` and `api on` open the EmuFleet window or use the
one that is open.

## Run an app

`emufleet call <tool> '<json>'` runs a tool and prints JSON.

```sh
emufleet call add_computer_app  '{"paths": ["/absolute/path/app.apk"]}'
emufleet call open_computer_app '{"app_id": "com.example.app"}'
```

Give `add_computer_app` all files of one app: its APK, its split APKs, or one
`.apks`, `.xapk` or `.apkm` file. Its answer has the `id` of the app. `app_id`
takes that id, or the name or package name when only one app has it.
`open_computer_app` returns when the app is on the screen, or fails with the
reason. An app that needs Google Play services does not run.

## Choose the phone

Apps run on phones. A phone is a profile with a model, a SIM, a place and its own
apps, and each app reads these values as on a real device. One phone is there
from the start, and an app goes to the phone that was used last.

```sh
emufleet call list_phone_models '{"maker": "Samsung"}'
emufleet call create_phone      '{"model_id": "samsung-galaxy-s24", "name": "Test", "country": "DE"}'
emufleet call add_computer_app  '{"paths": ["/absolute/path/app.apk"], "phone_id": "Test"}'
emufleet call update_phone      '{"phone_id": "Test", "device": {"battery": {"percent": 15}, "place": {"latitude": 48.14, "longitude": 11.58}}}'
emufleet call get_phone         '{"phone_id": "Test", "groups": ["battery", "place"]}'
```

- Place, battery, network and language change an open app at once. The model
  and the screen wait for its next start. `waiting` in the answer names them.
- `unseen` in the answer names values that apps cannot read yet.
- `null` brings the own value of the phone back.
- The same app on two phones has separate data. `duplicate_computer_app` with a
  `phone_id` puts it on another phone.

## Control an app

```sh
emufleet call control_computer_app '{"app_id": "com.example.app", "action": "view_tree"}'
emufleet call control_computer_app '{"app_id": "com.example.app", "action": "tap", "arguments": {"selector": "text=Sign in"}}'
emufleet call control_computer_app '{"app_id": "com.example.app", "action": "type_text", "arguments": {"selector": "hint=Email", "text": "me@example.com"}}'
emufleet call control_computer_app '{"app_id": "com.example.app", "action": "logs", "arguments": {"limit": 100}}'
emufleet call screenshot_computer_app '{"app_id": "com.example.app"}'
emufleet call close_computer_app      '{"app_id": "com.example.app"}'
```

- `view_tree` lists the elements on the screen with their texts.
- `tap` waits up to 5 seconds for its element. `text~=sign` finds a part of a
  text, in any case.
- `tap_at` and `swipe` take pixels of a full-size screenshot.
- `call screenshot_computer_app` saves a PNG in the current folder and prints
  its path. Read the file to see the screen.
- After an action, call `wait_for_idle` or `wait_for` before you look.
- https://bareapk.com/docs/control has every action and its arguments.
- `emufleet tools` lists the tools, and `emufleet tools update_computer_app`
  shows the arguments of one.
- `-` reads the arguments from stdin: `emufleet call add_computer_app - < app.json`.
  PowerShell needs this form, because it can drop the quotes of an argument:
  `'{"app_id": "com.example.app"}' | emufleet call open_computer_app -`.

Exit code 0 is success, 1 is a failure with the reason on stderr, and 2 is a
wrong command line.

## A machine without a screen

The app needs a display. On a Linux server or a CI machine, run this first, in
the shell that runs `emufleet`:

```sh
sudo apt install -y xvfb
Xvfb :99 -screen 0 1280x1000x24 &
export DISPLAY=:99
```

## Use MCP

```sh
emufleet connect                # the 31 clients and which have EmuFleet
emufleet connect claude-code    # add it, and turn on the API
```

The user then restarts the client. The tools have the same names as in `call`.
For another client, add the command `emufleet-mcp` with no arguments as a stdio
server.

## Use HTTP

`emufleet api status` prints the address and the token file. The body of a
request is the JSON of `call`:

```sh
curl -s -H "Authorization: Bearer $(cat "$TOKEN_FILE")" \
  -d '{"app_id": "com.example.app", "action": "view_tree"}' \
  http://127.0.0.1:47321/v1/tools/control_computer_app
```

Do not print the token or put it in a file of the project.

## When something fails

| Message | Do this |
|---|---|
| The local API is off | `emufleet api on` |
| EmuFleet has to download what Android apps need | `emufleet setup --accept-licenses`, after the user agrees |
| EmuFleet did not answer | Open the app. Connect shows why the API did not start |
| Another program answers on the port | `emufleet api on --port 47400` |
| This needs more free space than the disk has | Free some space, or set `EMUFLEET_DATA_DIR` to a folder on a larger disk |
| No app on this computer has the id or name | `emufleet call list_computer_apps` |
| This app was made for another type of processor | `emufleet call set_up_computer_apps '{"abi": "x86_64", "accept_license": true}'` with the `abi` that `list_computer_apps` shows |

## More

EmuFleet is free, with no account and no paid plan: https://emufleet.com/pricing.md

- Every tool: https://emufleet.com/docs/tools.md
- HTTP API: https://emufleet.com/docs/api.md
- MCP server: https://emufleet.com/docs/mcp.md
- Proxies and VPNs for an app: https://emufleet.com/docs/routes.md
- Appium and adb: https://emufleet.com/docs/appium.md
