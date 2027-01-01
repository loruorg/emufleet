# Security

Report a vulnerability in private, through GitHub:
[report a vulnerability](https://github.com/loruorg/emufleet/security/advisories/new).
Do not open a public issue, discussion or pull request for it.

Include the version, your OS, the steps to reproduce it and what an attacker
gains. We answer within 7 days, tell you what we found, and agree with you on
when the fix and the report become public.

Only the latest release gets security fixes.

## Scope

In scope: the EmuFleet app, its local API and MCP server, its updater and its
release files. Report a problem in the program that runs the apps to
[BareAPK](https://github.com/loruorg/bareapk/security/policy). The Android files
come from Google; report problems in them to Google.

## Checking a release

Every file of a release is in `SHA256SUMS.txt` and has a build provenance
attestation:

```sh
sha256sum --check --ignore-missing SHA256SUMS.txt
gh attestation verify <file> --repo loruorg/emufleet
```

The in-app updater installs only packages signed with the EmuFleet updater
key.
