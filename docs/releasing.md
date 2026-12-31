# Releasing

A tag `v<version>` releases that version. `.github/workflows/release.yml` does
the rest.

## Steps

1. Set the same version in `package.json`, `src-tauri/Cargo.toml` and
   `src-tauri/tauri.conf.json`, and let Cargo update `src-tauri/Cargo.lock`
   (`cargo check` in `src-tauri`). Write the changes for the release notes
   and the updater in `.github/notes/v<version>.md`. Without that file, the
   notes list the `feat`, `fix` and `perf` commit subjects since the last
   tag. Commit on main.
2. Tag and push: `git tag v0.2.0 && git push origin v0.2.0`.

   For a new BareAPK, run `node scripts/pin-bareapk.mjs <version>` before the
   tag and test it with Actions > Apps.
3. The workflow stops at once when the tag and a manifest disagree or a
   signing secret is empty. Then it runs the pull request checks, builds the
   four targets into a draft release, writes the index files, attests every
   file and publishes the release. Last, it points `flake.nix` on main at the
   new AppImage.
4. Within 3 hours the tap and the bucket pick up the release.
5. The website copies `docs/` of the new tag at its next deploy.

A failed run leaves the draft. Run the failed jobs again; the build jobs
replace their files in the draft. Delete the draft and the tag to start over.
A version with a hyphen (`v0.2.0-beta.1`) is a prerelease: the in-app updater,
the tap, the bucket and the flake skip it.

## Rehearsal

Actions > Release > Run workflow, with the tag to rehearse (`v0.2.0`), runs
every step from the chosen commit into a draft release: gates, the four builds
with signing and notarization, `latest.json`, `downloads.json` and
`SHA256SUMS.txt`. It does not publish, attest or change `flake.nix`, and it
needs no tag. Check the files in the draft.

Then run Actions > Guide with the same tag. It installs the Debian package of
the draft on a machine without a screen and does what `docs/agents.md` says
(`scripts/run-guide.sh`): setup, a device, a tap, a screenshot, an app, HTTP and
MCP. Delete the draft before you push the real tag.

Actions > Apps builds the chosen branch on Linux, macOS and Windows and runs a
real Android app there without an emulator (`scripts/run-apps.sh`). Look at the
pictures that it keeps. A step that fails on one system stops the release.

## Files of a release

| Target | Files |
| --- | --- |
| macOS arm64 | `EmuFleet_<v>_aarch64.dmg`, `EmuFleet_<v>_aarch64.app.tar.gz` and `.sig` |
| macOS x64 | `EmuFleet_<v>_x64.dmg`, `EmuFleet_<v>_x64.app.tar.gz` and `.sig` |
| Windows x64 | `EmuFleet_<v>_x64-setup.exe`, `EmuFleet_<v>_x64_en-US.msi`, each with `.sig`, `EmuFleet_<v>_x64-portable.zip` |
| Linux x64 | `EmuFleet_<v>_amd64.AppImage`, `.AppImage.zsync`, `EmuFleet_<v>_amd64.deb`, `EmuFleet-<v>-1.x86_64.rpm`, each package with `.sig` |
| All | `latest.json` (updater feed), `downloads.json` (website), `SHA256SUMS.txt` |

`downloads.json` is a fixed contract: the website reads it from
`https://github.com/loruorg/emufleet/releases/latest/download/downloads.json`.

## Secrets

Repository secrets, Settings > Secrets and variables > Actions:

| Name | Value |
| --- | --- |
| `TAURI_SIGNING_PRIVATE_KEY` | Updater signing key, the pair of the public key in `tauri.conf.json` |
| `TAURI_SIGNING_PRIVATE_KEY_PASSWORD` | Its password |
| `APPLE_CERTIFICATE` | Developer ID Application certificate, DER, base64 |
| `APPLE_CERTIFICATE_KEY` | Its private key, PEM, base64 |
| `APPLE_SIGNING_IDENTITY` | `Developer ID Application: <name> (<team id>)` |
| `APPLE_ID` | Apple ID that notarizes |
| `APPLE_PASSWORD` | App-specific password of that Apple ID |
| `APPLE_TEAM_ID` | Apple team ID |

Windows builds are not code-signed. The place for a certificate is marked in
the build job of `release.yml`.

## Repository settings

- A ruleset on main blocks deletion and force pushes. It has no required
  check: the `flake` job commits `flake.nix` to main with `GITHUB_TOKEN`, and
  a repository ruleset cannot let GitHub Actions bypass a required check.
- Dependabot's patch and minor updates merge when the `Checks passed` job is
  green: `dependabot-automerge.yml` waits for it.
- Settings > Code security: private vulnerability reporting on.

## Homebrew and Scoop

The release workflow cannot write to other repositories. Two repositories
poll the release every 3 hours instead, with their own `GITHUB_TOKEN`:

- `loruorg/homebrew-tap`: `Casks/emufleet.rb`, from `packaging/homebrew-tap/`.
  `brew tap loruorg/tap`, `brew trust loruorg/tap`, then
  `brew install --cask loruorg/tap/emufleet`. Homebrew 7 loads casks only
  from a trusted tap.
- `loruorg/scoop-bucket`: `bucket/emufleet.json`, from
  `packaging/scoop-bucket/`.
  `scoop bucket add loruorg https://github.com/loruorg/scoop-bucket`, then
  `scoop install loruorg/emufleet`

Change those files here and copy them to their repositories. The README of the
tap also covers other packages: change only its EmuFleet part. Run a workflow
there from its Actions tab to update at once.

## Installer art and icons

`scripts/installer-art.py` draws the disk image background and the Windows
installer bitmaps (`uv run scripts/installer-art.py`).
`scripts/generate-brand-assets.mjs` makes the app icons. Commit what they
write. `scripts/build-macos-dmg.sh` builds a disk image from an app bundle,
also locally.

## Local builds

`pnpm tauri build` makes the installers of the current OS without the updater
packages. `src-tauri/tauri.release.conf.json` adds them, and they need the
signing key:

```sh
TAURI_SIGNING_PRIVATE_KEY=... pnpm tauri build --config src-tauri/tauri.release.conf.json
```
