# Quickstart

From nothing to an Android app that a script or an AI agent controls.

## Key facts

- What it is: an open-source desktop app that runs Android apps on macOS,
  Windows and Linux, on phones that you make from a list of models.
- Who it is for: people who want an Android app or game on a computer, people
  with more than one account in an app, and developers who test how an app
  behaves on other phones, in other places and on other networks.
- Price: free, under the MIT license. There is no paid plan, trial, ad or
  account.
- How to start: get it from https://emufleet.com/download or with Homebrew,
  Scoop or Nix. Then drop an APK on the window. EmuFleet gets the
  Android files and opens the app.
- Main difference: there is no emulator and no virtual machine, and no Android
  Studio, Java or SDK to set up. Scripts and AI agents get a local HTTP API and
  an MCP server.

## 1. Install EmuFleet

macOS, with Homebrew:

```sh
brew tap loruorg/tap
brew trust loruorg/tap
brew install --cask loruorg/tap/emufleet
```

Windows x64, with Scoop:

```powershell
scoop bucket add loruorg https://github.com/loruorg/scoop-bucket
scoop install loruorg/emufleet
```

Linux x64, with Debian or Ubuntu:

```sh
curl -fL -o emufleet.deb https://emufleet.com/download/linux-x64-deb
sudo apt update && sudo apt install ./emufleet.deb
```

Linux x64, with Nix. Put a command of this page after `--`:

```sh
nix run github:loruorg/emufleet
nix run github:loruorg/emufleet -- check
```

Or download a file. Each address starts the download of the newest release:

| System | Address |
|---|---|
| macOS, Apple silicon | `https://emufleet.com/download/macos-arm64` (DMG) |
| macOS, Intel | `https://emufleet.com/download/macos-x64` (DMG) |
| Windows x64 | `https://emufleet.com/download/windows-x64` (installer) |
| Linux x64 | `https://emufleet.com/download/linux-x64` (AppImage), `-deb` or `-rpm` at the end for a package |

The computer needs:

| Part | Minimum |
|---|---|
| System | macOS 12 or later, Windows x64, or Linux x64 with glibc 2.35 or later (Ubuntu 22.04) |
| Free disk | 4 GB for the setup, and then the space that your apps take |
| Screen | A desktop session. A machine without a screen needs a [virtual one](agents.md#a-machine-without-a-screen) |

The steps from here work in the app or in a shell. An AI agent can do them all:
see [For coding agents](agents.md).

## 2. Open an app

Drop an APK on the window. Split APKs and `.apks`, `.xapk` and `.apkm` files
work too. The first drop downloads the Android files from Google, about 700 MB,
and accepts Google's Android SDK license. The window shows the size and the
license before you drop. Then the app opens. The same from a shell:

```sh
emufleet setup --accept-licenses
emufleet api on
emufleet call add_computer_app  '{"paths": ["/absolute/path/app.apk"]}'
emufleet call open_computer_app '{"app_id": "com.example.app"}'
```

An app that needs Google Play services does not run.

## 3. Turn on the local API

Open Connect and turn on "Local API and MCP", or run `emufleet api on`. It
listens on `http://127.0.0.1:47321` and is off until you turn it on. EmuFleet
writes the token to a file that only your user can read:

| System | Token file |
|---|---|
| macOS | `~/Library/Application Support/emufleet/api-token` |
| Linux | `~/.local/share/emufleet/api-token` |
| Windows | `%LOCALAPPDATA%\com.emufleet.desktop\api-token` |

## 4. Make the first call

```sh
emufleet call list_computer_apps
```

Over HTTP:

```sh
TOKEN_FILE="$HOME/Library/Application Support/emufleet/api-token"   # macOS
API=http://127.0.0.1:47321
curl -s -H "Authorization: Bearer $(cat "$TOKEN_FILE")" $API/v1/apps
```

The answer has `ready`, which is true after the setup, and the list `apps`. The
fields of an app that you need first are `id`, `name`, `package` and `state`:

```json
{"ready": true, "apps": [{"id": "3f0c...", "name": "Notes", "package": "com.example.notes", "state": "running"}]}
```

`app_id` takes the `id`, or the name or package name when only one app has it.

## 5. Connect an AI client

In Connect, open "Add to AI clients" and select Add. The same from a shell:

```sh
emufleet connect                # the 31 clients, and which have EmuFleet
emufleet connect claude-code
```

Restart the client after that. The [MCP page](mcp.md) has the entry for other
clients.

## 6. Test an app

```sh
emufleet call control_computer_app '{"app_id": "Notes", "action": "view_tree"}'
emufleet call control_computer_app '{"app_id": "Notes", "action": "tap", "arguments": {"selector": "text=Sign in"}}'
emufleet call control_computer_app '{"app_id": "Notes", "action": "logs", "arguments": {"limit": 100}}'
emufleet call screenshot_computer_app '{"app_id": "Notes"}'
```

`view_tree` lists the elements on the screen, and `tap` waits up to 5 seconds
for its element. BareAPK has
[a list of the actions](https://bareapk.com/docs/control). In PowerShell, send
the JSON through a pipe:

```powershell
'{"app_id": "Notes"}' | emufleet call open_computer_app -
```

Over HTTP, send the same JSON to `POST /v1/tools/<name>`.

The [tool reference](tools.md) has every tool with its arguments, and the
[HTTP API](api.md) page has the REST routes.
