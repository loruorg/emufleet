# Product

<!-- impeccable:product-schema 1 -->

## Platform

web

## Users
First: people who want to use an Android app on their computer and know
nothing about Android tooling, and people who use one app with several
accounts. Then developers and testers who need to see how an app behaves on
other phones, in other places and on other networks.

## Product Purpose
EmuFleet runs Android apps on a computer, each in a window of its own, through
BareAPK. There is no emulator and no virtual machine. Apps live on phones. A
phone is a profile: a model such as Google Pixel 8 or Xiaomi 14, a name, its own
apps with their data, its own internet route, and every value that an app can
read from a device: place, battery, network, SIM, sensors, files, language.
Success: a user with no Android tooling drops an APK on EmuFleet and uses it.
The same user makes a second phone with two presses, and the app there sees
another device.

## Positioning
One small, phone-sized app. It owns the whole stack natively, with no Java
tooling, and gives the same controls to scripts and AI agents through a local
HTTP API and an MCP server.

## Operating Context
- Desktop app (Tauri 2 webview, Next.js static export) with a phone-sized
  window. Apps open in windows of their own.
- The Android files (about 700 MB) and a browser for web pages download once.
- Agents and scripts reach the app on 127.0.0.1 through the local API / MCP.

## Capabilities and Constraints
- Phones: make from a model, rename, copy, remove, new identifiers. All values
  have good defaults from the model, fit together and can be changed. What
  changes on a real phone in use changes at once in its open apps.
- Apps: add, open, put on another phone, remove, one shared folder, theme,
  sound, notifications, adb and Appium.
- Models are offered with a build of Android 14 that their maker published,
  because BareAPK runs Android 14.
- No Google Play services, no device check of Google and no hardware key
  attestation: apps that need one of them do not run, and EmuFleet says so.
- Emulators are not part of the product. Never add or offer one.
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
- The catalog of phone models, with a source for each value.
- No testimonials, metrics or customer claims exist; do not invent any.

## Product Principles
1. One action to a running app, two to a new phone.
2. Self-contained: nothing outside EmuFleet's own data folder.
3. Motion explains state; content is always visible without it.
4. No Android word in the interface where a plain one exists.
5. Every control a human has, an agent has through the API.
