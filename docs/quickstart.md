# Quickstart

From nothing to an Android device that a script or an AI agent controls.

## Key facts

- What it is: an open-source desktop app that opens Android apps in windows of
  their own on macOS, Windows and Linux, and runs Google's official Android
  emulator for apps that need a whole phone.
- Who it is for: people who want to use an Android app or game on a computer,
  test Android apps, or control them from scripts or AI agents.
- Price: free, under the MIT license. There is no paid plan, trial, ad or
  account.
- How to start: get it from https://emufleet.com/download or with Homebrew,
  Scoop or Nix. Then drop an APK on the window. EmuFleet gets the
  Android files and opens the app.
- Main difference: an app starts without an emulator, Android Studio, Java or
  SDK setup. Scripts and AI agents get a local HTTP API and an MCP server with
  71 tools.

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
| Virtualization | Every Apple silicon Mac has it. On Windows, turn on Windows Hypervisor Platform. On Linux, your user needs access to `/dev/kvm` |
| Memory | 8 GB. With less, one device runs slowly |
| Free disk | 14 GB: 6 GB for the emulator and Android, and 8 GB for the first device |
| Screen | A desktop session. A machine without a screen needs a [virtual one](agents.md#a-machine-without-a-screen) |

```sh
sudo usermod -aG kvm "$USER"   # Linux: access to /dev/kvm. Then sign out and in
```

The steps from here work in the app or in a shell. An AI agent can do them all:
see [For coding agents](agents.md).

## 2. Set up the first device

Open EmuFleet and select "Download and start". The button shows the size, about
2.2 GB, and accepts Google's Android SDK license. EmuFleet downloads the platform
tools, the emulator and a system image from Google, creates a Pixel and boots
it. You need no Android Studio, Java or SDK. The same from a shell, without the
start of the device:

```sh
emufleet setup --accept-licenses
```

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
emufleet call list_devices
```

Over HTTP:

```sh
TOKEN_FILE="$HOME/Library/Application Support/emufleet/api-token"   # macOS
API=http://127.0.0.1:47321
curl -s -H "Authorization: Bearer $(cat "$TOKEN_FILE")" $API/v1/devices
```

The answer is a list. The fields you need first are `id`, `display_name` and
`status`:

```json
[{"id": "3f0c...", "display_name": "Pixel 10", "status": "running", "api_level": 36}]
```

A route or a tool takes the `id` or the exact display name. The examples use
"Pixel 10": put the name of your device there.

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
emufleet call start_device  '{"device_id": "Pixel 10"}'
emufleet call wait_for_boot '{"device_id": "Pixel 10"}'
emufleet call install_apk   '{"device_id": "Pixel 10", "path": "/absolute/path/app.apk"}'
emufleet call launch_app    '{"device_id": "Pixel 10", "package": "com.example.app"}'
emufleet call tap           '{"device_id": "Pixel 10", "text": "Sign in"}'
emufleet call screenshot    '{"device_id": "Pixel 10"}'
emufleet call logcat_tail   '{"device_id": "Pixel 10", "lines": 100}'
```

`start_device` opens no window, and changes nothing when the device runs already.
`open_window` shows the device on your screen. In PowerShell, send the JSON
through a pipe:

```powershell
'{"device_id": "Pixel 10"}' | emufleet call start_device -
```

Over HTTP, send the same JSON to `POST /v1/tools/<name>`.

`tap` takes the text of a button, or a point: `x` and `y` as fractions of the
screen from 0 to 1, so the same call works on each screen size. The [tool reference](tools.md) has every tool with its arguments,
and the [HTTP API](api.md) page has the REST routes.
