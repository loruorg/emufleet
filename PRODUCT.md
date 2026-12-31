# Product

<!-- impeccable:product-schema 1 -->

## Platform

web

## Users
First: people who want to use an Android app on their computer and know
nothing about Android tooling. Then developers and testers who run Android
apps and virtual devices on their own desktop (macOS, Windows, Linux), often
several at once, for app testing, QA and automation.

## Product Purpose
EmuFleet runs Android apps on a computer. An app opens in a window of its own
like any other program, through BareAPK, without an emulator. For apps that
need a whole Android phone (Google Play, a certain Android version, a foldable)
it also downloads, creates, runs and controls Google's emulators, without
Android Studio or a system Android install.
Success: a user with no Android tooling drops an APK on EmuFleet and uses the
app after one setup action. The same user gets a running emulator with one more.

## Positioning
One small, phone-sized app. Apps come first, emulators second. It owns the
whole stack natively (Android files, apps, SDK, images, devices, controls),
with no Java tooling, and gives the same controls to scripts and AI agents
through a local HTTP API and an MCP server.

## Operating Context
- Desktop app (Tauri 2 webview, Next.js static export) with a phone-sized
  window.
- Apps open in windows of their own. Live emulator screens stream into the app
  and into bare windows; the user taps and types into them.
- Long downloads (1 to 2 GB system images) run in the background.
- Agents and scripts reach the app on 127.0.0.1 through the local API / MCP.

## Capabilities and Constraints
- Apps: add, open, copy, remove, one shared folder, theme, sound, network. Each
  copy of an app has data of its own.
- Emulators, with 200+ backend commands: device lifecycle, AVD hardware editing, disk resize,
  console controls (battery, network, cellular, sensors, GPS routes, biometrics,
  fold), snapshots, capture, APK/package/file management, logcat, network tools,
  clone and batch operations, per-device locale and clipboard.
- Apps that need Google Play services or Play Integrity do not run without an
  emulator. EmuFleet says so and offers one.
- Must not depend on Android Studio, its SDK, `~/.android`, or Java.
- No telemetry. Free and open source (MIT).

## Brand Commitments
- Name: EmuFleet.
- Palette: black and white only. Color comes only from app icons and
  live screens.
- Logo: flat, minimal, modern, unique.
- No sidebar. Phone-sized window. 3D and 2D motion graphics, advanced
  animation, easy navigation and setup.

## Evidence on Hand
- Real device catalog in `src-tauri/src/catalog.rs`.
- No testimonials, metrics or customer claims exist; do not invent any.

## Product Principles
1. One action to a running app, one to a running emulator.
2. Self-contained: nothing outside EmuFleet's own data folder.
3. Motion explains state; content is always visible without it.
4. No Android word in the interface where a plain one exists.
5. Every control a human has, an agent has through the API.
