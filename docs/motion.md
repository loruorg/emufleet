# EmuFleet motion

Motion explains commands, state and place. The live device screens are the
focal surface: the glass lights when a device comes up, dims when it goes,
and first run ends by moving its frame onto the new device's screen.
Controls answer at once; animation never delays a command or supplies its
outcome.

## What moves

| Area | Behavior | Budget |
| --- | --- | --- |
| First run, arrival | The layer rises 24px into place when it opens by hand; on launch it is already there. | WAAPI transform, 360ms ease-out. |
| First run, progress | The device frame's glass fills from the bottom with ink as bytes land. The share is written across the glass. Checking the host passes a line down the glass. A package that lands draws its check. The run meter under the title fills in step. | Fill and meter are scaled planes, 420ms ease-out per update. Scan line: 1.6s ease-in-out, only while checking. Check: 320ms from 0.6 scale. |
| First run, Look around | The layer drops out of the window into the tabs; the fleet card holds the share and time left. Show brings it back. | 260ms ease-in, then the layer unmounts. |
| First run, hand-off | The new device's screen opens under the layer. Once its push settles, the frame moves and scales onto the device frame while the ink drains from its glass, the copy and plan drop away and the ground clears. The layer then goes and the device boots in place. | WAAPI: frame 620ms push-ease, glass drain 620ms, copy 220ms, ground 420ms after 160ms. Waits at most 1.2s for the push. |
| Tab switch | The new tab slides 20px in from the side it sits on in the tab bar, from 0.55 opacity. A keyboard switch (Cmd or Ctrl and a digit) is instant. | WAAPI, 240ms ease-out. |
| Stack | Push from the right, pop to the right from wherever the screen is, swipe back follows the pointer. | 380ms push, 300ms pop, push-ease. |
| Device glass | The first live picture powers on from 0.35 opacity and 2.5% large. A device whose picture goes (it stopped) powers down: the picture fades and settles back 1.5%, then the glass clears. | 360ms and 220ms, ease-out. |
| Device window | A new shape (a rotation) is there at once, and the window turns around its center. In full screen the strip slides out to the right 2s after the start and 400ms after the mouse left it, and slides back at the right edge. The menu grows out of its More button from 0.96 scale and 0.6 opacity. | Strip 220ms, menu 150ms, ease-out. The menu closes at once. |
| Boot | Four bars fill as the boot passes adb, system boot, the boot animation and the package manager; the step is named in plain words under them. The status ring fills with the same share. | 420ms fills; the pending bar sweeps. |
| Device commands | Start, stop and capture show three work lanes while pending; a confirmed command holds its acknowledgement for 1200ms. | Lanes cycle every 1200ms. |
| Downloads and installs | Measured fills use the shared 420ms transition; unknown totals use the sweep; queued work stays still. | 420ms. |
| Captures | New thumbnails settle 8px into the strip; the preview dialog arrives readable. | 360ms. |
| App icons | A press settles the icon to 0.92. While the app opens, closes or arrives, the icon stays at 0.74 inside a ring whose arc turns. A new app comes to rest in its place from 1.32 large. The icon under a dragged folder grows to 1.14. | Scale 220ms ease-out, press 120ms; ring 1.1s linear, only while busy; landing 460ms ease-out. |
| App drop and reopen | The drop card settles from 0.96. The bar with Reopen rises 12px when a changed option waits for the next start. | 220ms ease-out; 300ms push-ease. |
| Fleet stage | Cover flow with rubber band and flick; the front slab leans toward the pointer. With no devices a dashed ghost slab turns slowly. | Renders on demand; stops off screen. |

## Runtime contract

- `src/lib/motion.ts` and the `--dur-*` / `--ease-*` properties in
  `globals.css` are the one vocabulary. New motion uses them.
- Transform and opacity only. A fill is a scaled plane, never a width.
- Every element is complete at its plain style. An exit may end invisible
  only when the element is removed at its end.
- `useMotionReduced` combines the app setting with the live media query; the
  app setting cannot turn motion back on against a system request. Every CSS
  animation has an off rule under `html[data-motion="reduced"]` and under
  `prefers-reduced-motion` with `html[data-motion="system"]`; WAAPI code
  checks the same two sources. With reduced motion the hand-off is a plain
  switch to the device screen.
- Loops run only while their state is live (checking, booting, pending,
  downloading) and pause when the window is hidden.
- A wait for another element's animations ignores infinite ones and has a
  ceiling, so a paused loop cannot hold a transition.

## Deliberately static

The logo, the command palette (opened many times a day), keyboard tab
switches, log rows, list navigation, and the size of the device window while
an edge is dragged have no motion. Catalogs and fleet
tiles have no stagger.

## Checks

```bash
pnpm lint:js
pnpm test:js
pnpm build
node scripts/capture-screens.mjs <out-dir> --only setup-done
```

`scripts/capture-screens.mjs` drives the dev harness in `src/dev/`; the
`speed` query parameter (`/?scene=fresh&speed=10`) makes the fake setup
finish in about two seconds, for filming the hand-off frame by frame.
