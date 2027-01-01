# EmuFleet motion

Motion explains commands, state and place. Controls answer at once, and an
animation never delays a command or supplies its outcome.

## What moves

| Area | Behavior | Budget |
| --- | --- | --- |
| First run, arrival | The layer rises 24px into place when it opens by hand; on launch it is already there. | WAAPI transform, 360ms ease-out. |
| First run, progress | The frame's glass fills from the bottom with ink as bytes land. The share is written across the glass. | A scaled plane, 420ms ease-out for each update. |
| First run, Look around | The layer drops out of the window into the tabs. The line over the grid holds the share, and a press brings the layer back. | 260ms ease-in, then the layer unmounts. |
| Tab switch | The new tab slides 20px in from the side it sits on in the tab bar, from 0.55 opacity. A keyboard switch (Cmd or Ctrl and a digit) is instant. | WAAPI, 240ms ease-out. |
| Stack | Push from the right, pop to the right from wherever the screen is, swipe back follows the pointer. | 380ms push, 300ms pop, push-ease. |
| Downloads and installs | Measured fills use the shared 420ms transition; unknown totals use the sweep; queued work stays still. | 420ms. |
| App icons | A press settles the icon to 0.92. While the app opens, closes or arrives, the icon stays at 0.74 inside a ring whose arc turns. A new app comes to rest in its place from 1.32 large. The icon under a dragged folder grows to 1.14. | Scale 220ms ease-out, press 120ms; ring 1.1s linear, only while busy; landing 460ms ease-out. |
| App drop and reopen | The drop card settles from 0.96. The bar with Reopen rises 12px when a changed option waits for the next start. | 220ms ease-out; 300ms push-ease. |
| Fronts of phones | A press settles the front to 0.96, in the head of the Apps tab to 0.94. | 220ms and 120ms ease-out. |
| Map, pin | After a search the pin comes down 14px on its place. | 320ms ease-out. |
| Map, flight | The map flies to a place that is chosen in the search, to the pin, or to a whole track. A far flight goes up first, so that the eye can follow it. A drag or a wheel ends it. | 620ms, cubic ease-out, drawn on a canvas. With reduced motion the map is there at once. |
| Map, on the way | The arrow goes on once a second with each step that the phone makes, and turns with the way. | No animation of its own. |

## Runtime contract

- `src/lib/motion.ts` and the `--dur-*` / `--ease-*` properties in
  `globals.css` are the one vocabulary. New motion uses them.
- Transform and opacity only. A fill is a scaled or moved plane, never a width.
- Every element is complete at its plain style. An exit may end invisible
  only when the element is removed at its end.
- `useMotionReduced` combines the app setting with the live media query; the
  app setting cannot turn motion back on against a system request. Every CSS
  animation has an off rule under `html[data-motion="reduced"]` and under
  `prefers-reduced-motion` with `html[data-motion="system"]`; WAAPI code
  checks the same two sources.
- Loops run only while their state is live (an app that opens, a download) and pause when the window is hidden.
- A wait for another element's animations ignores infinite ones and has a
  ceiling, so a paused loop cannot hold a transition.

## Deliberately static

The logo, the command palette (opened many times a day), keyboard tab
switches, the charge of the battery under a finger, and lists have no motion.
The grid of phones has no stagger.

## Checks

```bash
pnpm lint:js
pnpm test:js
pnpm build
node scripts/capture-screens.mjs <out-dir> --only setup-apps-done,phone-place-abroad
```

`scripts/capture-screens.mjs` drives the dev harness in `src/dev/`; the
`speed` query parameter (`/?scene=fresh&speed=10`) makes the fake setup
finish in about two seconds.
