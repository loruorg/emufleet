# EmuFleet motion

Motion explains commands, state and place. Controls answer at once. Animation
never delays a command or supplies its outcome.

## What moves

| Area | Behavior | Budget |
| --- | --- | --- |
| First run, arrival | The layer rises 24px into place when it opens by hand; on launch it is already there. | WAAPI transform, 360ms ease-out. |
| First run, progress | The glass of the frame fills from the bottom with ink as bytes land. The share is written across the glass. The meter under the title fills in step. | Fill and meter are scaled planes, 420ms ease-out per update. |
| First run, Look around | The layer drops out of the window into the tabs. | 260ms ease-in, then the layer unmounts. |
| Tab switch | The new tab slides 20px in from the side it sits on in the tab bar, from 0.55 opacity. A keyboard switch (Cmd or Ctrl and a digit) is instant. | WAAPI, 240ms ease-out. |
| Stack | Push from the right, pop to the right from wherever the screen is, swipe back follows the pointer. | 380ms push, 300ms pop, push-ease. |
| Downloads | Measured fills use the shared 420ms transition. Unknown totals use the sweep. Queued work stays still. | 420ms. |
| App icons | A press settles the icon to 0.92. While the app opens, closes or arrives, the icon stays at 0.74 inside a ring whose arc turns. A new app comes to rest in its place from 1.32 large. The icon under a dragged folder grows to 1.14. | Scale 220ms ease-out, press 120ms; ring 1.1s linear, only while busy; landing 460ms ease-out. |
| App drop and reopen | The drop card settles from 0.96. The bar with Reopen rises 12px when a changed option waits for the next start. | 220ms ease-out; 300ms push-ease. |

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
  checks the same two sources.
- Loops run only while their state is live (pending, downloading, an app that
  is open) and pause when the window is hidden.

## Deliberately static

The logo, the command palette (opened many times a day), keyboard tab switches
and list navigation have no motion.

## Checks

```bash
pnpm lint:js
pnpm test:js
pnpm build
node scripts/capture-screens.mjs <out-dir> --only setup
```

`scripts/capture-screens.mjs` drives the dev harness in `src/dev/`.
