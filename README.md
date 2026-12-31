<div align="center">
  <img src="public/brand/emufleet-app.svg" width="96" height="96" alt="EmuFleet icon">
  <h1>EmuFleet</h1>
  <p><strong>The free, open-source BlueStacks alternative.</strong><br>
  Android apps in windows of their own on macOS, Windows and Linux.</p>
  <p>
    <a href="https://emufleet.com/download"><strong>Download</strong></a>
    &nbsp;·&nbsp; <a href="https://emufleet.com">Website</a>
    &nbsp;·&nbsp; <a href="docs/game-controls.md">Game controls</a>
    &nbsp;·&nbsp; <a href="https://emufleet.com/docs">Docs</a>
    &nbsp;·&nbsp; <a href="docs/mcp.md">MCP server</a>
    &nbsp;·&nbsp; <a href="docs/api.md">API</a>
    &nbsp;·&nbsp; <a href="PRIVACY.md">Privacy</a>
  </p>
  <p>
    <a href="https://github.com/loruorg/emufleet/releases/latest"><img alt="Latest release" src="https://img.shields.io/github/v/release/loruorg/emufleet?style=flat-square&color=111111&label=release"></a>
    <a href="https://github.com/loruorg/emufleet/releases"><img alt="Downloads" src="https://img.shields.io/github/downloads/loruorg/emufleet/total?style=flat-square&color=111111"></a>
    <a href="LICENSE"><img alt="MIT license" src="https://img.shields.io/badge/license-MIT-111111?style=flat-square"></a>
  </p>
</div>

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/assets/hero-dark.gif">
  <img alt="The EmuFleet window with a grid of app icons, and Weather, Chess and Music open in windows of their own" src="docs/assets/hero-light.gif">
</picture>

Drop an APK on EmuFleet and the app opens like any other program, with no
emulator to start. When an app needs a whole Android phone, EmuFleet runs
Google's own emulator too, with game controls, macros and many devices at once.
It sends no telemetry.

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

## Android apps without an emulator

[BareAPK](https://bareapk.com) runs the app as a normal program of your
computer. There is no phone to boot.

- The first tab is a home screen. One click opens an app, or brings its window
  to the front.
- Add an app by dropping an APK, its split APKs or an `.apks`, `.xapk` or
  `.apkm` file anywhere on the window.
- Give an app a folder of your computer. Android sees it as `Computer`.
- "Make a copy" gives you the same app a second time with data of its own, for
  a second account.
- Each app has its own theme, sound, notifications, microphone and internet
  access, which can go through one of your proxies or VPNs.
- Appium, adb and Android Studio can connect to an app. Turn on "Appium and adb"
  in its details. [Appium and adb](docs/appium.md) has the settings.

Apps that need Google Play services do not run this way.
EmuFleet then offers to open the app in an emulator.

Games and apps made of web pages need Chrome, Chromium, Edge or Brave. If the
computer has none, EmuFleet gets Chrome for Testing from Google, about 200 MB.

The first app needs the Android files from Google once, about 700 MB. The
download starts when you drop the app, and the app opens when they are here.

## One click to a running emulator

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/assets/onboarding-dark.gif">
  <img align="right" width="300" alt="First run: one button downloads 1.93 GB, then a Pixel boots" src="docs/assets/onboarding-light.gif">
</picture>

The Emulators tab shows what will download and how big it is. One button gets
the emulator and a system image, creates a Pixel and boots it. You can look
around while it downloads.

If your computer needs a fix first, EmuFleet tells you what to do: turn on
virtualization, free some disk space, reconnect, or resume a download that
stopped.

An emulator window is the bare Android screen with a strip of buttons beside
it.

<br clear="right">

## Play, automate, save power

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/assets/features-dark.gif">
  <img alt="Game controls with WASD hints, one macro on three synced phones, and background devices in eco mode" src="docs/assets/features-light.gif">
</picture>

- Game controls: keys and the mouse become taps, holds, swipes, a WASD
  joystick, aim and fire. Each app gets its own profile, which turns on when
  the app comes to the front. Gamepads work too. Start from the shooter, MOBA
  or runner template. See [docs/game-controls.md](docs/game-controls.md).
- Macros: record what you do on a device, edit the steps, and play them back
  at 0.25x to 4x, a number of times or until you stop them. One macro plays
  on many devices at once, scaled to each screen.
- Multi-instance sync: one device leads, the others copy each tap and key.
- Eco mode: devices that no window shows get a low CPU priority. Pause
  freezes a device and keeps its state. See
  [docs/performance.md](docs/performance.md).

## What you get

- A fleet of phones, tablets and foldables with live screens. Tap, type,
  pinch and rotate with the mouse. Open each device in its own window, pin it
  on top or make it full screen, or put all of them on one wall.
- 360 device presets: 306 phones, 28 tablets and 26 foldables.
- Every Android system image that Google publishes, with Google Play where
  Google ships it: download, update and remove them from the library.
- Device controls: battery, network, cellular, calls and SMS, sensors, shake,
  rotation, fold posture, GPS position and routes, the webcam as a camera,
  snapshots, screenshots, screen recording, files, logcat and a shell.
- One folder of your computer for each emulator. It is `Computer` in Android,
  and changes on either side are on the other side within seconds.
- Drop an APK on an emulator to install it there. Drop photos and videos to
  put them in the gallery. Open a link or deep link on the device.
- Per-device routes through HTTP, HTTPS, SOCKS, Shadowsocks, VLESS, VMess,
  Trojan or WireGuard. See [docs/routes.md](docs/routes.md).
- A local API and MCP server with 71 tools for scripts and AI agents. One tap
  adds EmuFleet to 31 AI clients. See [docs/quickstart.md](docs/quickstart.md),
  [docs/mcp.md](docs/mcp.md) and [docs/api.md](docs/api.md).
- Light and dark themes, keyboard shortcuts and a command palette.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/assets/screens-dark.png">
  <img alt="Android versions, New emulator, Location and Apps screens" src="docs/assets/screens-light.png">
</picture>

## EmuFleet and BlueStacks

| | EmuFleet | BlueStacks |
|---|---|---|
| Price | Free | Free with ads, or USD 7.99 a month without ads |
| Source code | Open, MIT license | Closed |
| Systems | macOS (Apple silicon and Intel), Windows, Linux | Windows and macOS |
| Android | Every version Google publishes images for | Android 7.1 to 13 in BlueStacks 5. Android 16 in the BlueStacks Desktop beta for Windows and macOS |
| Game controls, macros, multi-instance sync | Yes | Yes |
| For scripts and AI agents | Local HTTP API and MCP server with 71 tools | A skill file for Claude and Codex over ADB, in BlueStacks Desktop |

Checked on 30 December 2026. Sources and more detail:
[emufleet.com/vs/bluestacks](https://emufleet.com/vs/bluestacks).

## Install

| System | Download |
|---|---|
| macOS, Apple silicon | [DMG](https://emufleet.com/download/macos-arm64) |
| macOS, Intel | [DMG](https://emufleet.com/download/macos-x64) |
| Windows x64 | [Installer](https://emufleet.com/download/windows-x64) · [MSI](https://emufleet.com/download/windows-x64-msi) · [Portable ZIP](https://emufleet.com/download/windows-x64-zip) |
| Linux x64 | [AppImage](https://emufleet.com/download/linux-x64) · [DEB](https://emufleet.com/download/linux-x64-deb) · [RPM](https://emufleet.com/download/linux-x64-rpm) |

All files, with their SHA-256 sums, are on the
[releases page](https://github.com/loruorg/emufleet/releases/latest).

macOS, with Homebrew:

```sh
brew tap loruorg/tap
brew trust loruorg/tap
brew install --cask loruorg/tap/emufleet
```

Windows, with Scoop:

```powershell
scoop bucket add loruorg https://github.com/loruorg/scoop-bucket
scoop install loruorg/emufleet
```

Linux, with Nix:

```sh
nix run github:loruorg/emufleet
```

The macOS builds are signed and notarized. The Windows builds are not signed
yet, so SmartScreen asks once before the first start. On Linux, your user needs
access to `/dev/kvm`. EmuFleet updates itself.

Google ships the Android emulator only for these four systems, so there are no
builds for Linux on ARM or Windows on ARM.

## Command line

Homebrew, Scoop and the Linux packages install the command `emufleet`:

```sh
emufleet check                      # what setup still needs
emufleet setup --accept-licenses    # emulator, system image and a first device
emufleet api on                     # local HTTP API and MCP server
emufleet connect claude-code        # add the MCP server to an AI client
emufleet call list_devices          # run one of the 71 tools
```

A coding agent starts with `emufleet instructions`, which prints
[docs/agents.md](docs/agents.md). The skill for agents installs with
`npx skills add loruorg/emufleet`.

## Privacy

EmuFleet has no account, no telemetry and no ads. It connects to Google for the
Android tools and the browser for web pages, to GitHub for updates, and to the
proxies and VPNs that you add.
See the [privacy policy](https://emufleet.com/privacy) and the
[terms](https://emufleet.com/terms).

## Data folders

EmuFleet keeps the SDK, devices and settings in an `emufleet` folder in the
platform data directory, and its download cache in an `emufleet` folder in the
platform cache directory. On Windows both are in
`%LOCALAPPDATA%\com.emufleet.desktop`. `EMUFLEET_DATA_DIR` and
`EMUFLEET_CACHE_DIR` change these locations.

## Build from source

You need Node.js 26, pnpm, Rust stable and the
[Tauri 2 system dependencies](https://v2.tauri.app/start/prerequisites/).

```sh
pnpm install
pnpm tauri dev      # run the app
pnpm lint           # Biome, TypeScript, rustfmt, clippy, typos
pnpm test           # JS and Rust unit tests
pnpm tauri build    # installers for this system
```

`src/` is the Next.js interface and `src-tauri/` is the Rust app. See
[CONTRIBUTING.md](CONTRIBUTING.md).

## Star History

<a href="https://gitdebt.com/loruorg/emufleet?ref=readme">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="https://api.gitdebt.com/api/repos/loruorg/emufleet/chart.svg?theme=dark&animate=1" />
    <img alt="Cumulative GitHub stars for loruorg/emufleet over time" src="https://api.gitdebt.com/api/repos/loruorg/emufleet/chart.svg?theme=light&animate=1" />
  </picture>
</a>

## Contributors

<a href="https://gitdebt.com/loruorg/emufleet?ref=readme">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="https://api.gitdebt.com/api/repos/loruorg/emufleet/stats/contributors.svg?theme=dark&animate=1" />
    <img alt="Everyone who has landed commits in loruorg/emufleet, ranked by commit count" src="https://api.gitdebt.com/api/repos/loruorg/emufleet/stats/contributors.svg?theme=light&animate=1" />
  </picture>
</a>

## License

[MIT](LICENSE). Third-party notices are in
[THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md).
