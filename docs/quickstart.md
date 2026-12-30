# Quickstart

From nothing to an Android device that a script or an AI agent controls.

## Key facts

- What it is: an open-source desktop app that installs and runs Google's
  official Android emulator, many devices at once, on macOS, Windows and Linux.
- Who it is for: people who test Android apps, control Android devices from
  scripts or AI agents, or play Android games on a computer.
- Price: free, under the MIT license. There is no paid plan, trial, ad or
  account.
- How to start: get it from https://emufleet.com/download or with Homebrew,
  Scoop or Nix. One button then downloads the emulator and starts a Pixel.
- Main difference: it needs no Android Studio, Java or SDK setup, and it has a
  local HTTP API and an MCP server with 60 tools for scripts and AI agents.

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

Linux x64, with Nix:

```sh
nix run github:loruorg/emufleet
```

Or download a file. Each address starts the download of the newest release:

| System | Address |
|---|---|
| macOS, Apple silicon | `https://emufleet.com/download/macos-arm64` (DMG) |
| macOS, Intel | `https://emufleet.com/download/macos-x64` (DMG) |
| Windows x64 | `https://emufleet.com/download/windows-x64` (installer) |
| Linux x64 | `https://emufleet.com/download/linux-x64` (AppImage), `-deb` or `-rpm` at the end for a package |

The computer needs hardware virtualization. Every Apple silicon Mac has it. On
Windows, turn on Windows Hypervisor Platform. On Linux, your user needs access
to `/dev/kvm`:

```sh
sudo usermod -aG kvm "$USER"   # then sign out and in
```

## 2. Start the first device

Open EmuFleet and select "Download and start". The button shows the size, 1 to
2 GB, and accepts Google's Android SDK license. EmuFleet downloads the platform
tools, the emulator and a system image from Google, creates a Pixel and boots
it. You need no Android Studio, Java or SDK.

## 3. Turn on the local API

Open Connect and turn on "Local API and MCP". It listens on
`http://127.0.0.1:47321` and is off until you turn it on. EmuFleet writes the
token to a file that only your user can read:

| System | Token file |
|---|---|
| macOS | `~/Library/Application Support/emufleet/api-token` |
| Linux | `~/.local/share/emufleet/api-token` |
| Windows | `%LOCALAPPDATA%\com.emufleet.desktop\api-token` |

## 4. Make the first call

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

A route or a tool takes the `id` or the exact display name.

## 5. Connect an AI client

In Connect, open "Add to AI clients" and select Add. For Claude Code from a
shell, with Homebrew or Scoop:

```sh
claude mcp add emufleet -- emufleet-mcp
```

The command holds no token: `emufleet-mcp` finds the running app and reads the
token itself. The [MCP page](mcp.md) has other clients and the HTTP address.

## 6. Test an app

```sh
call() { curl -s -H "Authorization: Bearer $(cat "$TOKEN_FILE")" -d "$2" "$API/v1/tools/$1"; echo; }

call start_device  '{"device_id": "Pixel 10"}'
call wait_for_boot '{"device_id": "Pixel 10"}'
call install_apk   '{"device_id": "Pixel 10", "path": "/absolute/path/app.apk"}'
call launch_app    '{"device_id": "Pixel 10", "package": "com.example.app"}'
call tap           '{"device_id": "Pixel 10", "x": 0.5, "y": 0.9}'
call screenshot    '{"device_id": "Pixel 10", "save_to_directory": "/tmp"}'
call logcat_tail   '{"device_id": "Pixel 10", "lines": 100}'
```

`tap` takes fractions of the screen from 0 to 1, so the same call works on each
screen size. The [tool reference](tools.md) has every tool with its arguments,
and the [HTTP API](api.md) page has the REST routes.
