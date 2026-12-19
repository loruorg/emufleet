# Product

<!-- impeccable:product-schema 1 -->

## Platform

web

## Users
Developers and testers who run Android virtual devices on their own desktop
(macOS, Windows, Linux), often several at once, for app testing, QA and
automation.

## Product Purpose
EmuFleet is a self-contained Android emulator manager. It downloads its own
Android SDK, system images and device profiles, creates and runs virtual
devices, and controls them (state, sensors, location, apps, files, logs,
snapshots, capture) without Android Studio or a system Android install.
Success: a user with no Android tooling installs EmuFleet and has a running
device after one setup action.

## Positioning
One small, phone-sized app that owns the whole emulator stack (SDK, images,
devices, controls) natively, with no Java tooling, and exposes the same
control surface to scripts and AI agents through a local HTTP API and an MCP
server.

## Operating Context
- Desktop app (Tauri 2 webview, Next.js static export) with a phone-sized
  window.
- Live device screens stream into the app; the user taps and types into them.
- Long downloads (1 to 2 GB system images) run in the background.
- Agents and scripts reach the app on 127.0.0.1 through the local API / MCP.

## Capabilities and Constraints
- 200+ backend commands: device lifecycle, AVD hardware editing, disk resize,
  console controls (battery, network, cellular, sensors, GPS routes, biometrics,
  fold), snapshots, capture, APK/package/file management, logcat, network tools,
  clone and batch operations, per-device locale and clipboard.
- Must not depend on Android Studio, its SDK, `~/.android`, or Java.
- No telemetry. Free and open source (MIT).

## Brand Commitments
- Name: EmuFleet.
- Palette: black and white only. Color comes only from live device screens.
- Logo: flat, minimal, modern, unique.
- No sidebar. Phone-sized window. 3D and 2D motion graphics, advanced
  animation, easy navigation and setup.

## Evidence on Hand
- Real device catalog in `src-tauri/src/catalog.rs`.
- No testimonials, metrics or customer claims exist; do not invent any.

## Product Principles
1. One action to a running device.
2. Self-contained: nothing outside EmuFleet's own data folder.
3. Motion explains state; content is always visible without it.
4. Every control a human has, an agent has through the API.
