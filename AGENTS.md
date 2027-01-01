# EmuFleet

EmuFleet runs Android apps on a computer without an emulator, on phones that
the user makes: a Tauri 2 app with a Rust backend in `src-tauri/` and a Next.js
static-export frontend in `src/`. Read `PRODUCT.md` first.

## Working rules

- Preserve unrelated work in the dirty tree. Inspect before editing and keep
  changes scoped to the requested files.
- Do not commit device identifiers, package inventories or generated reports.
- Run focused checks for the files changed, then the normal lint/build gates in
  proportion to the change.
- Every interactive control must work, and no content may be clipped.
- What a person gives the app starts all of its work at once: a dropped or
  chosen app is downloaded for, set up and prepared with no other press, no
  question and no setup screen between. What they have to know (a size, a
  license) stands where they drop it.
- The app sends no telemetry, analytics or crash reports. Do not add any. A new
  network destination must be listed in `PRIVACY.md`.

## Checks

```bash
pnpm lint      # Biome, TypeScript, rustfmt, clippy, typos
pnpm test      # node --test over src/**/*.test.mjs, then cargo test --lib
pnpm build     # static export into dist/
```

`pnpm tauri dev` runs the app. `pnpm tauri build` makes the installers for the
current OS.

## Docs that the app prints or serves

- `docs/tools.md` and `docs/openapi.json` come from the tool tables. After a
  change of a tool or a route, run
  `UPDATE_DOCS=1 cargo test --lib api::reference` in `src-tauri`.
- `emufleet instructions` prints `docs/agents.md`. Change it together with
  `src-tauri/src/cli/`, and keep `scripts/run-guide.sh` equal to its steps.
- The website shows the `docs/` folder of the newest release tag.

## Module conventions

Files that everyone has to touch become merge bottlenecks. Give every new piece
of work its own file so parallel agents never edit the same blob.

- A new Tauri command goes in its own `src-tauri/src/commands/<area>.rs`.
  `commands/mod.rs` holds only `pub mod` lines and the `pub use` re-exports that
  keep `commands::<fn>` resolvable for `generate_handler!` in `lib.rs`. Add the
  command to the handler list; do not move commands into `mod.rs`.
- A new subsystem gets its own `src-tauri/src/<area>/` directory with a `mod.rs`,
  not another top-level file and not an extra module inside an existing area.
- New UI strings go in their own `src/i18n/locales/en/<area>.json` and are
  registered in the merge list in `src/i18n/index.ts`. Keys stay namespaced by
  area, so `t("<area>.key")` resolves after the deep merge. Never reintroduce a
  single flat locale file.
- New shared TypeScript types go in their own `src/types/<area>.ts`, one file per
  area, rather than growing a shared catch-all module.

<!-- BEGIN:nextjs-agent-rules -->

## This is NOT the Next.js you know

This version has breaking changes — APIs, conventions, and file structure may all differ from your training data. Read the relevant guide in `node_modules/next/dist/docs/` (resolved from this file's directory; in monorepos the `next` package may not be visible from the repo root) before writing any code. Heed deprecation notices.

This block is written and re-added by `next dev` — verify at `node_modules/next/dist/server/lib/generate-agent-files.js`. Removing it from a diff only re-creates the uncommitted change; committing it with your work keeps the tree clean.

<!-- END:nextjs-agent-rules -->

<!-- BEGIN:nextjs-agent-upgrade -->

## Next.js upgrade reminders

Upgrade reminders emitted by this project's installed Next.js CLI during `next dev` or `next build` are part of the `experimental.agentUpgrade` workflow. Follow these reminders' instructions while respecting user instructions declining upgrades.

<!-- END:nextjs-agent-upgrade -->
