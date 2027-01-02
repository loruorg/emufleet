<div align="center">
  <img src="public/brand/emufleet-app.svg" width="96" height="96" alt="EmuFleet icon">
  <h1>EmuFleet</h1>
  <p><strong>Android apps on your computer, on the phone you choose.</strong><br>
  Free and open source, for macOS, Windows and Linux. No emulator.</p>
  <p>
    <a href="https://emufleet.com/download"><strong>Download</strong></a>
    &nbsp;·&nbsp; <a href="https://emufleet.com">Website</a>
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

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset=".github/images/phones-dark.webp">
    <img src=".github/images/phones-light.webp" width="900" alt="Three screens of EmuFleet: the apps of a Google Pixel 8, the phone with its place, battery and internet, and its place on a map of Berlin">
  </picture>
</p>

Drop an APK on EmuFleet and the app opens in a window of its own. It runs on a
phone that you make: a Google Pixel, a Samsung Galaxy, a Xiaomi or another
model. The app sees that model, and the place, battery and network that you set.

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

## Phones

One phone is there from the start, a Google Pixel 9. For another one, choose a
model. It gets its own identifiers, such as the serial number, Android ID and
IMEI, and keeps them until you ask for new ones.

- Each phone has its own apps and data. The same app on two phones can use two
  accounts.
- Place: press the map, search for a city, paste coordinates, or let the phone
  walk, cycle or drive to another place. It also follows a GPX, KML or KMZ file.
- Battery: level, charger and battery saver.
- Internet: Wi-Fi or mobile network, signal, SIM, and a proxy or VPN for all
  apps of the phone: HTTP, HTTPS, SOCKS, Shadowsocks, VLESS, VMess, Trojan or
  WireGuard. See [docs/routes.md](docs/routes.md).
- Country and language: a country brings its language, time zone, SIM and place.
  A phone can also take them from the address of its proxy or VPN.
- Camera: choose a picture or a film, and apps see it through the camera, such
  as a code that they scan.
- Files: add photos and downloads, and add, replace or hide a file at any path.
- Contacts, messages, calls, calendar and the names of other apps: a new phone
  has none, and you add what an app has to find.
- "What apps see" lists every value, from the build of the maker to the
  processor, memory, screen, graphics and sensors. You can change each one.

Place, battery, network, camera and contacts change at once in apps that are
open. All phones run Android 14.

## Apps

[BareAPK](https://bareapk.com) runs an Android app as a normal program of your
computer.

- The first tab is the home screen of a phone. One click opens an app, or brings
  its window to the front.
- Add an app by dropping an APK, its split APKs or an `.apks`, `.xapk` or
  `.apkm` file anywhere on the window.
- Give an app a folder of your computer. Android sees it as `Computer`.
- Each app has its own theme, sound, notifications and microphone access.
- Appium, adb and Android Studio can connect to an app. Turn on "Appium and adb"
  in its details. [Appium and adb](docs/appium.md) has the settings.

The first app needs the Android files from Google once, about 700 MB. The
download starts when you drop the app, and the app opens when they are here.

Games and apps made of web pages need Chrome, Chromium, Edge or Brave. If the
computer has none, EmuFleet gets Chrome for Testing from Google, about 200 MB.

Firefox and Chromium for Android run too. Games that draw only with Vulkan need a
graphics driver with Vulkan on Windows and Linux. On a Mac, EmuFleet gets
MoltenVK from GitHub for them, 5 MB.

Apps that need Google Play services, Google's device check or a proof from the
security chip of a phone do not run. Many banking apps are among them.

## Scripts and AI agents

A local API and an MCP server make phones, change them and control apps. One
click adds EmuFleet to an AI client, and it knows 31 of them. See
[docs/quickstart.md](docs/quickstart.md), [docs/mcp.md](docs/mcp.md) and
[docs/api.md](docs/api.md).

## EmuFleet and BlueStacks

| | EmuFleet | BlueStacks |
|---|---|---|
| Price | Free | Free with ads, or USD 7.99 a month without ads |
| Source code | Open, MIT license | Closed |
| Systems | macOS (Apple silicon and Intel), Windows, Linux | Windows and macOS |
| How apps run | As programs of the computer | In an emulator |
| Android | Android 14 | Android 7.1 to 13 in BlueStacks 5. Android 16 in the BlueStacks Desktop beta for Windows and macOS |
| Phone models | A list of real models, and each value can be changed | A list of profiles, or a maker, brand and model number of your own |
| Google Play | No | Yes |
| Game controls, macros, multi-instance sync | No | Yes |
| For scripts and AI agents | Local HTTP API and MCP server | A skill file for Claude and Codex over ADB, in BlueStacks Desktop |

Sources and more detail:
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
yet, so SmartScreen asks once before the first start. EmuFleet updates itself.
There are no builds for Linux on ARM or Windows on ARM.

## Command line

Homebrew, Scoop and the Linux packages install the command `emufleet`:

```sh
emufleet check                      # what setup still needs
emufleet setup --accept-licenses    # the Android files that apps need
emufleet api on                     # local HTTP API and MCP server
emufleet connect claude-code        # add the MCP server to an AI client
emufleet call list_phones           # run a tool
```

A coding agent starts with `emufleet instructions`, which prints
[docs/agents.md](docs/agents.md). The skill for agents installs with
`npx skills add loruorg/emufleet`.

## Privacy

EmuFleet has no account, no telemetry and no ads. It connects to Google for the
Android files and the browser for web pages, to GitHub for updates, BareAPK and
MoltenVK, and to the proxies and VPNs that you add. Phones and their values stay on your
computer. See the [privacy policy](https://emufleet.com/privacy) and the
[terms](https://emufleet.com/terms).

## Data folders

EmuFleet keeps the Android files, the phones with their apps and data, and the
settings in an `emufleet` folder in the platform data directory, and its download cache in
an `emufleet` folder in the platform cache directory. On Windows both are in
`%LOCALAPPDATA%\com.emufleet.desktop`. `EMUFLEET_DATA_DIR` and
`EMUFLEET_CACHE_DIR` change these locations.

Version 0.3 ran Android emulators. Their files stay on the disk until you
delete them: Settings, Storage, shows their size and has a button for it.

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
