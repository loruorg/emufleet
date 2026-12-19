<div align="center">
  <img src="public/brand/emufleet-app.svg" width="96" height="96" alt="EmuFleet icon">
  <h1>EmuFleet</h1>
  <p><strong>Android emulators without Android Studio.</strong><br>
  Free and open source, for macOS, Windows and Linux.</p>
  <p>
    <a href="https://emufleet.com/download"><strong>Download</strong></a>
    &nbsp;·&nbsp; <a href="https://emufleet.com">Website</a>
    &nbsp;·&nbsp; <a href="docs/api.md">API and MCP</a>
    &nbsp;·&nbsp; <a href="PRIVACY.md">Privacy</a>
  </p>
  <p>
    <a href="https://github.com/loruorg/emufleet/releases/latest"><img alt="Latest release" src="https://img.shields.io/github/v/release/loruorg/emufleet?style=flat-square&color=111111&label=release"></a>
    <a href="https://github.com/loruorg/emufleet/releases"><img alt="Downloads" src="https://img.shields.io/github/downloads/loruorg/emufleet/total?style=flat-square&color=111111"></a>
    <a href="LICENSE"><img alt="MIT license" src="https://img.shields.io/badge/license-MIT-111111?style=flat-square"></a>
  </p>
</div>

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/assets/hero-dark.png">
  <img alt="EmuFleet windows: first-run download, the fleet, a running Android device and the local API" src="docs/assets/hero-light.png">
</picture>

EmuFleet gets the official Android emulator and system images from Google,
creates devices, and runs them from one phone-sized window. You do not need
Android Studio, Java or an SDK setup. Everything stays in EmuFleet's own
folder.

## One click to a running device

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/assets/onboarding-dark.gif">
  <img align="right" width="300" alt="First run: one button downloads 1.93 GB, then a Pixel boots" src="docs/assets/onboarding-light.gif">
</picture>

The first launch shows what will download and how big it is. One button gets
the emulator and a system image, creates a Pixel and boots it. You can look
around while it downloads.

If your computer needs a fix first, EmuFleet tells you what to do: turn on
virtualization, free some disk space, reconnect, or resume a download that
stopped.

After that, EmuFleet opens straight to your fleet.

<br clear="right">

## What you get

- A fleet of phones, tablets and foldables with live screens. You tap and type
  into them, and you can open each device in its own window or all of them on
  one wall.
- 360 device presets with the screen size, density and memory of the real
  model.
- Every Android system image that Google publishes: download, update and remove
  them from the library.
- Device controls: battery, network, cellular, sensors, rotation, fold
  posture, GPS position and routes, snapshots, screenshots, screen recording,
  APK install by drag and drop, files, logcat and a shell.
- Per-device routes through HTTP, HTTPS, SOCKS, Shadowsocks, VLESS, VMess,
  Trojan or WireGuard. See [docs/routes.md](docs/routes.md).
- A local API and MCP server with 47 tools for scripts and AI agents. One tap
  adds EmuFleet to 31 AI clients. See [docs/api.md](docs/api.md).
- Light and dark themes, keyboard shortcuts and a command palette.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/assets/screens-dark.png">
  <img alt="Library, new device, location and apps screens" src="docs/assets/screens-light.png">
</picture>

## Install

| System | Download |
|---|---|
| macOS, Apple silicon | [DMG](https://emufleet.com/download/macos-arm64) |
| macOS, Intel | [DMG](https://emufleet.com/download/macos-x64) |
| Windows x64 | [Installer](https://emufleet.com/download/windows-x64) · [MSI](https://emufleet.com/download/windows-x64-msi) · [Portable ZIP](https://emufleet.com/download/windows-x64-zip) |
| Linux x64 | [AppImage](https://emufleet.com/download/linux-x64) · [DEB](https://emufleet.com/download/linux-x64-deb) · [RPM](https://emufleet.com/download/linux-x64-rpm) |

All files, with their SHA-256 sums, are on the
[releases page](https://github.com/loruorg/emufleet/releases/latest).

```sh
brew tap loruorg/tap
brew trust loruorg/tap
brew install --cask loruorg/tap/emufleet              # macOS
scoop bucket add loruorg https://github.com/loruorg/scoop-bucket
scoop install loruorg/emufleet                        # Windows
nix run github:loruorg/emufleet                       # Linux
```

The macOS builds are signed and notarized. The Windows builds are not signed
yet, so SmartScreen asks once before the first start. On Linux, your user needs
access to `/dev/kvm`. EmuFleet updates itself.

Google ships the Android emulator only for these four systems, so there are no
builds for Linux on ARM or Windows on ARM.

## Privacy

EmuFleet has no telemetry, analytics, crash reports or account. It connects
only to Google for SDK downloads, to GitHub for updates, and to the proxies you
add. [PRIVACY.md](PRIVACY.md) lists each connection.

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

## License

[MIT](LICENSE). Third-party notices are in
[THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md).
