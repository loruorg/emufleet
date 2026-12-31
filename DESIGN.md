---
name: EmuFleet
description: A precise instrument for a fleet of Android devices. The chrome is black and white; the only colour is in app icons and on the glass of a running device.
colors:
  ground: "#000000"
  panel: "#111111"
  raised: "#1e1e1e"
  track: "#333333"
  muted: "#9c9c9c"
  ink: "#ededed"
  signal: "#ffffff"
  overlay: "rgba(0, 0, 0, 0.66)"
  lip: "rgba(255, 255, 255, 0.06)"
  ground-light: "#f2f2f2"
  panel-light: "#ffffff"
  raised-light: "#e8e8e8"
  track-light: "#c8c8c8"
  muted-light: "#5c5c5c"
  ink-light: "#161616"
  signal-light: "#000000"
  overlay-light: "rgba(0, 0, 0, 0.34)"
  lip-light: "rgba(255, 255, 255, 0.8)"
typography:
  display:
    fontFamily: "Technor, ui-sans-serif, system-ui, sans-serif"
    fontSize: "1.875rem"
    fontWeight: 400
    lineHeight: "2.125rem"
    letterSpacing: "0.01em"
  headline:
    fontFamily: "Technor, ui-sans-serif, system-ui, sans-serif"
    fontSize: "1.375rem"
    fontWeight: 400
    lineHeight: "1.75rem"
  card-title:
    fontFamily: "Technor, ui-sans-serif, system-ui, sans-serif"
    fontSize: "1rem"
    fontWeight: 400
    lineHeight: "1.375rem"
  title:
    fontFamily: "Technor, ui-sans-serif, system-ui, sans-serif"
    fontSize: "0.8125rem"
    fontWeight: 400
    lineHeight: "1.1875rem"
    letterSpacing: "0.025em"
  wordmark:
    fontFamily: "Technor, ui-sans-serif, system-ui, sans-serif"
    fontSize: "0.75rem"
    fontWeight: 400
    lineHeight: "1.0625rem"
    letterSpacing: "0.14em"
  body:
    fontFamily: "system-ui, -apple-system, Segoe UI, Roboto, Helvetica, Arial, sans-serif"
    fontSize: "0.8125rem"
    fontWeight: 400
    lineHeight: "1.1875rem"
  body-row:
    fontFamily: "system-ui, -apple-system, Segoe UI, Roboto, Helvetica, Arial, sans-serif"
    fontSize: "0.875rem"
    fontWeight: 400
    lineHeight: "1.25rem"
  button:
    fontFamily: "system-ui, -apple-system, Segoe UI, Roboto, Helvetica, Arial, sans-serif"
    fontSize: "0.8125rem"
    fontWeight: 500
    lineHeight: "1.1875rem"
  label:
    fontFamily: "system-ui, -apple-system, Segoe UI, Roboto, Helvetica, Arial, sans-serif"
    fontSize: "0.75rem"
    fontWeight: 500
    lineHeight: "1rem"
    letterSpacing: "0.06em"
  caption:
    fontFamily: "system-ui, -apple-system, Segoe UI, Roboto, Helvetica, Arial, sans-serif"
    fontSize: "0.75rem"
    fontWeight: 400
    lineHeight: "1rem"
  label-tab:
    fontFamily: "system-ui, -apple-system, Segoe UI, Roboto, Helvetica, Arial, sans-serif"
    fontSize: "0.6875rem"
    fontWeight: 500
    lineHeight: 1
  data:
    fontFamily: "Tabular, ui-monospace, SF Mono, Menlo, monospace"
    fontSize: "0.75rem"
    fontWeight: 400
    lineHeight: "1.0625rem"
    fontFeature: "tnum"
  data-micro:
    fontFamily: "Tabular, ui-monospace, SF Mono, Menlo, monospace"
    fontSize: "0.625rem"
    fontWeight: 400
    lineHeight: "0.875rem"
    fontFeature: "tnum"
rounded:
  sm: "8px"
  md: "12px"
  lg: "16px"
  group: "18px"
  xl: "22px"
  card: "24px"
  full: "9999px"
spacing:
  unit: "4px"
  gutter: "16px"
  gutter-title: "20px"
  group-gap: "24px"
  control: "44px"
  row: "48px"
  bar-top: "44px"
  bar-bottom: "68px"
components:
  button-solid:
    backgroundColor: "{colors.ink}"
    textColor: "{colors.ground}"
    typography: "{typography.button}"
    rounded: "{rounded.full}"
    height: "40px"
    padding: "0 18px"
  button-solid-hover:
    backgroundColor: "{colors.signal}"
  button-solid-large:
    backgroundColor: "{colors.ink}"
    textColor: "{colors.ground}"
    rounded: "{rounded.full}"
    height: "48px"
    padding: "0 24px"
  button-soft:
    backgroundColor: "{colors.raised}"
    textColor: "{colors.ink}"
    typography: "{typography.button}"
    rounded: "{rounded.full}"
    height: "40px"
    padding: "0 18px"
  button-ghost:
    backgroundColor: "transparent"
    textColor: "{colors.ink}"
    typography: "{typography.button}"
    rounded: "{rounded.full}"
    height: "40px"
    padding: "0 18px"
  button-ghost-hover:
    backgroundColor: "{colors.raised}"
  button-destructive-hover:
    backgroundColor: "{colors.ink}"
    textColor: "{colors.ground}"
  button-round:
    backgroundColor: "transparent"
    textColor: "{colors.ink}"
    rounded: "{rounded.full}"
    size: "36px"
  button-round-hover:
    backgroundColor: "{colors.raised}"
  button-create:
    backgroundColor: "{colors.ink}"
    textColor: "{colors.ground}"
    rounded: "{rounded.full}"
    size: "48px"
  group:
    backgroundColor: "{colors.panel}"
    rounded: "{rounded.group}"
  group-heading:
    textColor: "{colors.muted}"
    typography: "{typography.label}"
    padding: "0 12px 8px"
  row:
    textColor: "{colors.ink}"
    typography: "{typography.body-row}"
    padding: "10px 16px"
    height: "48px"
  row-hover:
    backgroundColor: "{colors.raised}"
  input:
    backgroundColor: "{colors.raised}"
    textColor: "{colors.ink}"
    typography: "{typography.body-row}"
    rounded: "{rounded.md}"
    height: "44px"
    padding: "0 14px"
  segmented:
    backgroundColor: "{colors.raised}"
    textColor: "{colors.muted}"
    rounded: "{rounded.full}"
    height: "44px"
    padding: "3px"
  segmented-thumb:
    backgroundColor: "{colors.track}"
    textColor: "{colors.ink}"
    rounded: "{rounded.full}"
  switch-on:
    backgroundColor: "{colors.ink}"
    rounded: "{rounded.full}"
    width: "48px"
    height: "28px"
  switch-off:
    backgroundColor: "{colors.track}"
    rounded: "{rounded.full}"
    width: "48px"
    height: "28px"
  switch-knob:
    backgroundColor: "{colors.ground}"
    rounded: "{rounded.full}"
    size: "24px"
  meter:
    backgroundColor: "{colors.track}"
    rounded: "{rounded.full}"
    height: "4px"
  status-bar:
    backgroundColor: "{colors.ground}"
    textColor: "{colors.ink}"
    height: "44px"
  tab-bar:
    backgroundColor: "{colors.ground}"
    textColor: "{colors.muted}"
    typography: "{typography.label-tab}"
    height: "68px"
  tab-bar-active:
    textColor: "{colors.ink}"
  status-dot:
    textColor: "{colors.ink}"
    size: "12px"
  stage:
    rounded: "{rounded.card}"
    height: "clamp(17rem, 44vh, 24rem)"
  palette:
    backgroundColor: "{colors.raised}"
    rounded: "{rounded.xl}"
    width: "min(33.5rem, 100vw - 24px)"
  sheet:
    backgroundColor: "{colors.raised}"
    rounded: "{rounded.xl}"
---

# Design System: EmuFleet

## Overview

**Creative North Star: "Lit Glass"**

EmuFleet is a phone-sized window that holds Android apps and a fleet of emulators. The chrome is an instrument: true black (or paper), seven greys, exact type and no ornament. The only colours in the app are those that Android draws: app icons and the glass of a running device. The eye goes to them, and they look alive against the quiet around them.

The grammar is a phone OS: a status bar, a tab bar with a solid round Create, one stack of screens per tab, large titles that move into the header, grouped lists, round buttons. Density is moderate: one column, 48px rows, 16px gutters.

The system rejects the dashboard-with-sidebar, the neon-glass console and technical-drawing ornament (crop marks, dimension callouts, exploded diagrams). It has no hue in the chrome, no glow and no backdrop blur.

**Key Characteristics:**
- Seven tones per theme. Every other token is a role name for one of them.
- Colour only where Android draws it: app icons, live frames, screenshots, captures.
- Status is carried by the form of a mark.
- Devices are slabs and frames; dark glass is off, lit glass is on.
- Phone OS navigation inside a 360 to 544px column.
- Motion explains state and always starts from a visible resting state.

### Direction contract

- THESIS: a precise, quiet instrument whose only colour is the live Android screens it holds.
- OWN-WORLD: true black ground (dark, the default) or paper (light); matte device slabs and frames; seven greys; Technor uppercase for names and titles, system sans for the interface, Tabular for data.
- FORM: phone OS grammar (status bar, tab bar with a solid round Create, one stack per tab, swipe back).
- PINNED BY THE OWNER: black and white only; Technor, Tabular and system-ui; the existing logo; no tags or pills as labels, italics, negative tracking, dividers, bordered containers, diagrams, breadcrumbs, section numbers or emoji.

### Motion

Sources: `src/lib/motion.ts` (Motion helpers) and the `--dur-*` / `--ease-*` custom properties in `src/styles/globals.css`. `docs/motion.md` lists every moving part.

| Token | Value | Use |
| --- | --- | --- |
| feedback | 120ms (exit 80ms) | Press, hover, focus |
| state | 220ms (exit 150ms) | A value or status changed, a picture powering down |
| tab | 240ms | Tab switch slide |
| layout | 360ms (exit 240ms) | A pane, a row reorder, a picture powering on, the first-run layer rising |
| fill | 420ms | Meters, the setup glass fill |
| push | 380ms | Stack push, bottom sheet rise |
| pop | 300ms | Stack pop |
| handoff | 620ms | The first-run frame moving onto the new device's screen |
| ease-out | cubic-bezier(0.16, 1, 0.3, 1) | Every arrival |
| ease-in-out | cubic-bezier(0.65, 0, 0.35, 1) | A value between two held states, loops |
| ease-in | cubic-bezier(0.55, 0, 1, 0.45) | Departures of a whole layer only |
| push-ease | cubic-bezier(0.32, 0.72, 0, 1) | Stack, sheet, segmented thumb, switch knob, the handoff |
| springs | bounce 0 | `select` 360ms, `pane` 320ms, `value` 220ms |

**The Visible Rest Rule.** Every element is complete at its plain style. Motion uses CSS keyframes with only a `from` frame, WAAPI started on an element that is already at rest, CSS transitions, or `useReveal()` (transform, colour and at most 1.5px blur; `opacity`, `visibility`, `display`, `clipPath`, `scale` and `height` are rejected at compile time). A stalled or throttled webview shows the finished screen. An exit may end invisible only when the element is removed at its end (the first-run layer, a picture that powers down).

**The Composite Rule.** Moving parts animate `transform` and `opacity` only. Fills are scaled planes (`scaleX`, `scaleY`), never widths.

**The Reduced Motion Rule.** `MotionProvider` sets `html[data-motion]` to `reduced` or `system`. Every animated class has an off rule under `html[data-motion="reduced"]` and under `@media (prefers-reduced-motion: reduce)` with `html[data-motion="system"]`; WAAPI code checks `useMotionReduced()` or the same two sources. The app choice cannot override a system request. Loops pause under `html[data-window-hidden="true"]`. Keyboard shortcuts never animate.

## Colors

Seven tones per theme, from ground to signal. No token has hue.

| Token | Dark | Light | Role |
| --- | --- | --- | --- |
| ground | #000000 | #f2f2f2 | Window, status bar, tab bar, stack layers, a pressed surface. Also the WebGL fog and `theme-color`. |
| panel | #111111 | #ffffff | Grouped lists, cards. In light also the floating layers. |
| raised | #1e1e1e | #e8e8e8 | Soft button, hover, fields and wells. In dark also the floating layers. |
| track | #333333 | #c8c8c8 | Empty half of a meter, switch off, segmented thumb in dark, a drawn line, the soft button hover |
| muted | #9c9c9c | #5c5c5c | Secondary text, group headings, chevrons, quiet marks (a stopped ring) |
| ink | #ededed | #161616 | Text, icons, solid button, meter fill, live marks, focus ring |
| signal | #ffffff | #000000 | The loudest value: solid button hover, a failure mark |

Role names (`--sunken`, `--float`, `--well`, `--hover`, `--raised-hover`, `--thumb`, `--hairline`, `--faint`, `--ring`, `--stopped`, `--running`, `--booting`, `--error` and their `-ink` forms) point at the seven and are declared on `:root` and on every `.dark` element, so a dark island (a device frame) resolves its roles from its own tones. Theme tokens are `@theme inline`, so a utility class resolves on the element that uses it.

Three values are not tones: the `lip` top highlight, the `cast` shadow of floating layers, and the `overlay` scrim. Under `prefers-contrast: more`, ink goes to the extreme and muted and track step up.

The 3D stage reads a fuller named ramp (`--night-*`, `--paper-*`) for its materials; those shades never reach the 2D interface.

### Named Rules

**The Two Inks Rule.** Black and white only, by the owner's instruction (30 Aug 2026). Every chrome colour has R = G = B. A coloured pixel outside an app icon or device glass is a bug.

**The Lit Glass Rule.** Colour appears only where Android draws it: app icons, live frames, posters, screenshots and recordings. An app without an icon has its first letter on a neutral tile. A stopped device has dark glass.

**The Form Carries Status Rule.** A solid disc runs, a filling ring boots, an empty ring is stopped, a struck ring failed. Tone only ranks loudness.

**The Inversion Rule.** A destructive control (`data-destructive`) is quiet at rest. On hover its surface becomes ink and its label ground; on press the surface is muted. Nothing else inverts.

## Typography

**Display Font:** Technor (self-hosted woff2, weight 400 only) with ui-sans-serif, system-ui
**Body Font:** system-ui stack
**Data Font:** Tabular (true monospace, weights 400 and 500) with ui-monospace, SF Mono, Menlo

### Hierarchy

| Role | Face | Size / line | Weight | Tracking | Case | Use |
| --- | --- | --- | --- | --- | --- | --- |
| display | Technor | 30 / 34px | 400 | 0.01em | Upper | Large screen title, first-run title |
| headline | Technor | 22 / 28px | 400 | 0 | Upper | Device name on the front card, a setup failure title |
| card-title | Technor | 16 / 22px | 400 | 0 | Upper | Cards, empty states |
| title | Technor | 13 / 19px | 400 | 0.025em | Upper | Compact header title |
| wordmark | Technor | 12px | 400 | 0.14em | Upper | Status bar name |
| body | System | 13 / 19px | 400 | 0 | Sentence | Default text |
| body-row | System | 14 / 20px | 400 | 0 | Sentence | Row labels, input values |
| button | System | 13px (12 sm, 14 lg) | 500 | 0 | Sentence | Buttons |
| label | System | 12 / 16px | 500 | 0.06em | Upper | Group headings |
| caption | System | 12 / 16px | 400 | 0 | Sentence | Row descriptions, group footers |
| data | Tabular | 12 / 17px | 400 | 0 | As data | Sizes, speeds, times left, serials, ports, screen specs |
| data-large | Tabular | 28px | 400 | 0 | As data | The share on the setup glass, the boot timer |

**The Uppercase Display Rule.** Technor is always uppercase and only names things: titles, device names, card titles, the wordmark.

**The Data Face Rule.** Tabular, with `tabular-nums`, sets only real data. A row detail switches to Tabular when it holds a digit.

No italics. Tracking is never negative.

## Layout

- Window (Tauri): 430 x 880 default, minimum 360 x 640. Content column max 34rem (544px), centred. No sidebar.
- Vertical frame: status bar 44px; each screen has a 44px header and a scroll body; the tab bar (68px) floats over the bottom. The first-run layer covers the tabs and pins its one action above the bottom edge, so the action is visible at every window height.
- Rhythm: 4px base, 24px between groups, rows at least 48px, controls 44px, round icon buttons 36px.
- Fleet stage: `clamp(17rem, 44vh, 24rem)` high; `clamp(11rem, 28vh, 15rem)` with an empty fleet, so the empty state's button stays in view.
- Dialogs are bottom sheets below 640px wide and centred panels (max 520px) above.

## Elevation & Depth

Depth comes from tone and one real 3D layer. A surface sits one tone off its parent; `.lip` adds a 1px top highlight. Resting surfaces have no drop shadow, no border and no backdrop blur.

| Role | Value | Use |
| --- | --- | --- |
| lip | `inset 0 1px 0 0 var(--lip)` | Cards, sheets, palette |
| cast | `0 1px 1px var(--cast-near), 0 10px 24px -12px var(--cast-far)` | Palette, sheet, toast only |
| thumb | `0 1px 2px rgba(0,0,0,0.3), 0 2px 6px rgba(0,0,0,0.15)` | Switch knob, range thumb |
| device frame | `0 30px 60px -30px var(--cast-far)` | The device frame on the device screen |

### 3D stages

Two react-three-fiber canvases: the fleet stage (`src/components/phone/stage/`) and the Create stage (`src/components/create/stage-scene.tsx`). Both draw matte slabs with an outline; the live glass is unlit and not tone-mapped, so a running screen keeps its colour. Live textures are at most 512px wide; a slab out of view frees its textures. Every canvas loads through `next/dynamic` with `ssr: false`, renders on demand, stops its frame loop off screen, and has a flat outline fallback when WebGL is missing. Neither stage carries crop marks or dimension lines; the screen size is data text under the stage.

## Shapes

- Radii: 8px and 12px inside; 18px grouped lists and the device window's menu; 22px palette and sheets; 24px stage card; full round for buttons, switches, segmented controls and meters. Device frames: 36px outside, 28px at the glass; wall tiles 14px and 10px.
- Strokes: icons on a 20-unit grid, 1.7 stroke, round caps (2.0 for the active tab and Create).
- Dashed means absent (the empty-fleet ghost slab). A diagonal strike means failed (a status ring, the first-run glass).
- Logo: two offset rounded slabs with the overlap cut out, one path in `currentColor` from `src/components/icons/logo-geometry.json`.

## Components

### Buttons

Round and still on hover. Sizes: sm 32px, md 40px, lg 48px; weight 500. Solid (ink fill, ground label) is the one main action of a screen and hovers to signal. Soft is raised and hovers to track. Ghost has no fill. Round icon buttons are 36px and always labelled. Press scales to 0.96 over 120ms. Disabled is 0.45 opacity.

### Grouped lists

A group is a panel on the ground with 18px corners, no border, no dividers. Optional muted label heading, optional muted footer. Rows are at least 48px: a 28px icon slot, a 14px label, a 12px muted description, a right detail (Tabular when it holds a digit), a muted chevron when pressable. Hover is raised; press sinks to ground.

### Inputs

44px raised well, 12px radius, no border. Focus is the global 2px ink ring at 1px offset. Segmented control: raised track, thumb slides over 320ms push-ease. Switch: 48 x 28, ink on, track off. Meter: 4px track, ink plane scaled by `scaleX`.

### Navigation

- Status bar (44px): logo and wordmark, status readouts, download ring, search. It drags the window.
- Tab bar (68px): Apps, Emulators, Add, Connect, Settings. A 3 x 24px ink marker slides over the active tab. Add is a 48px solid ink circle that turns into a close mark.
- Stack: push from the right over 380ms; pop to the right over 300ms from wherever the screen is; swipe back from the left edge or with two fingers. A tab switch slides the new tab 20px in from the side it sits on, 240ms; a keyboard switch is instant.
- Command palette: opens and closes at once.

### First run

The window's first screen on a computer where neither apps nor emulators are ready, over the tabs. It sets up apps:
- The device frame with dark glass and the logo. The glass fills from the bottom with ink over the whole setup; the share is written across it in Tabular, legible on both halves by `difference` blend. The icon of a chosen app takes the place of the logo. A failure strikes the glass.
- The title ("Android apps on your computer") and one sentence. A dropped or chosen app is the only step: its Android files download at once, with no "Set up" button, and the app opens at the end, also when the user looks around meanwhile. The apps that wait stand in one group, and a press on another one opens that one first.
- One pinned action, "Choose an app". Under it "I need a whole Android phone", which goes to the emulator setup, and one line with the size and Google's license, because the drop starts the download. During the run: bytes, speed and time left; "Look around" and "Cancel". A stopped setup has "Continue".
- On the Apps tab, a ring around the icon of an app that waits fills with the download, and a line above the grid says which app opens.
- A failure replaces the title with its fix: No connection, Free up disk space, This computer is not supported, Setup stopped, with the backend's sentence under Details.

The emulator setup is the same layer, opened from the Emulators tab or from "I need a whole Android phone":
- The same frame. Checking the host passes a line down the glass. A failure strikes the glass.
- The title ("Android emulators"), one sentence, then the plan: each package with its size, the Android version picker, the first device; total size and free disk in Tabular.
- One pinned action: "Download 1.9 GB and start", with the licence line under it. During the run: bytes, speed and time left over a 4px meter; "Look around" and "Cancel". "Look around" drops the layer into the tabs; the Emulators tab then shows a setup card with the share and time left, and Show brings the layer back.
- A failure replaces the title with its fix: Turn on virtualization (steps for this OS), Free up disk space (needed and free), No connection (retries when the network returns), Download stopped (Resume), with the backend's sentence under Details.
- At the end the new device's screen opens under the layer and the frame moves onto that screen's frame while the ink drains from its glass; the layer clears and the device boots in place. If the layer was hidden, a toast says the device is starting, with Open.

### Fleet stage

A cover flow of slabs, 16px in from the edges, with previous and next buttons. Under it the front card: the device name (headline), status dot, state and Android version, the screen in Tabular (`6.3″ · 1280×2856 · 495 dpi`), then Start and Details (stopped) or Open and Stop (running). "All devices" lists every device; Select makes a batch selection. With no devices the stage shows a dashed ghost slab and the empty state offers "Start a phone" (one-tap setup of a default phone) and "Choose a model".

### Wall

Every device as a tile: a 4px dark bezel around black glass. Running tiles show the live picture; others show their state on the glass.

### Device strip

One pill of round 36px buttons with 2px between them and 12px between groups, on the panel tone, 44px across. The order is fixed: power, volume up, volume down, rotate, screenshot, then back, home, overview. It is a row under the live screen on the device screen, and a column in the device window. Icons only: each has a tooltip and an accessible name.

### Device window

The bare screen of one device and, 8px to its right, the device strip. Nothing else: no title bar, frame, name or caption. The ground is transparent, so the desktop shows in the gap and around the strip. The device name is only the system's window title.

- The screen reaches every edge of its shape. Its corners are at least as round as those that Android draws into the picture, which the app asks each device for (14.7% of the short side on a Pixel 10). The least is 8% on a phone and 4% on a tablet. There is no shadow: the system would draw it around the see-through rectangle.
- The window always has the shape of the screen, so no bar is beside the picture. A 5px see-through rim outside the screen holds the resize edges, and the cut corners hold the corner grips. The short side of the screen is at least 160px.
- The strip starts with Close and Minimize at 28px and ends with More. Its empty parts, the column under it, and a drag that starts on a button move the window.
- A key shows only when it works. A stopped, booting or paused device has Close, Minimize and More. A stopped screen is dark glass with one 80px start button.
- In a short window the keys fold into More from the least used: screenshot, volume, overview, power, home. Rotate and Back stay longest. Nothing is cut off.
- More opens a menu over the screen beside its button: folded keys, Keep on top, Full screen, Macros, game controls when there are any, All controls (the device screen of the main window), Stop.
- A rotation turns the window around its center, inside the display. Size and place are kept for each device. A new window opens beside the main one.
- Full screen shows the screen on black with square corners. The strip slides out after 2 seconds and comes back at the right edge. Esc and F11 leave.
- On a Linux desktop without a compositor nothing can show through: the ground is solid, the screen has square corners and there is no rim.

### Device screen

A dark frame (36px radius, 8px padding) holds the live screen. The first live picture powers on (from 0.35 opacity and 2.5% large, 360ms); a stopped device's picture powers down (fades and settles back 1.5%, 220ms) before the glass clears. While booting, the glass shows four bars and the step in plain words ("Starting Android"). The device strip lies under it as a row. Section groups (Device, Simulate, Operate, Contents, Advanced) push section screens.

## Do's and Don'ts

### Do:
- **Do** use only the seven tones and their role names.
- **Do** keep colour on device glass only.
- **Do** show status by the form of the mark.
- **Do** start every animation from a visible resting state, animate only transform and opacity, and add the reduced-motion off rules with it.
- **Do** give each screen one solid button for its main action.
- **Do** set figures in Tabular and names in uppercase Technor.
- **Do** design for a window 360 to 544px wide.

### Don't:
- **Don't** add hue, glow, glass panels or backdrop blur.
- **Don't** add crop marks, dimension callouts, exploded diagrams, dividers, bordered containers, tag pills, section numbers, italics, negative tracking or emoji.
- **Don't** animate from `opacity: 0`, `display: none`, zero height or a hiding `clip-path` on content that stays.
- **Don't** animate a keyboard shortcut.
- **Don't** lift or scale a button on hover.
- **Don't** run a 3D frame loop off screen or render a canvas on the server.
