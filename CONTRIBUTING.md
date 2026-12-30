# Contributing

Bug reports, ideas and pull requests are welcome. For a large change, open an
issue first, so we can agree on the approach before you write it.

## Set up

You need Node.js (the version in `.node-version`), pnpm, Rust stable and the
[Tauri prerequisites](https://v2.tauri.app/start/prerequisites/) for your OS.

```sh
pnpm install
pnpm tauri dev
```

## Before a pull request

```sh
pnpm lint    # Biome, TypeScript, rustfmt, clippy, typos
pnpm test    # node --test, then cargo test --lib
pnpm build   # static export into dist/
```

CI runs the same checks on Linux, macOS and Windows.

## Conventions

- Commit subjects are conventional commits: `feat: ...`, `fix: ...`,
  `perf: ...`, `refactor: ...`, `docs: ...`, `chore: ...`. The release notes
  list the `feat`, `fix` and `perf` subjects, so write them for users.
- New code follows the module rules in `AGENTS.md`: one file per Tauri command
  area, one folder per subsystem, one locale file and one types file per area.
- UI text goes in `src/i18n/locales/en/`, never inline.
- The app sends no telemetry. A new network destination must be listed in
  `PRIVACY.md`.
- Do not change `pnpm-lock.yaml` or `src-tauri/Cargo.lock` unless the pull
  request is about dependencies.

## Pull requests

Keep each one to one change. Say what it changes and how you tested it, and add
a screenshot for a UI change.

EmuFleet is under the [MIT license](LICENSE). Before we can merge your pull
request, you must agree to the
[Contributor License Agreement](CONTRIBUTOR_LICENSE_AGREEMENT.md): tick its box
in the pull request description. The agreement also lets us offer EmuFleet
under other licenses. You keep all rights to use your work in other places.

Releases: see [docs/releasing.md](docs/releasing.md).
