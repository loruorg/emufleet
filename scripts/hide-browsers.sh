#!/usr/bin/env bash
# Takes the browsers that BareAPK can use away from a computer of GitHub, so that it is one without a browser. Never run it
# on a computer that somebody uses.
set -euo pipefail
if [ "${GITHUB_ACTIONS:-}" != true ]; then
  echo "This is only for the computers of GitHub." >&2
  exit 1
fi

away() { if [ -e "$1" ]; then "${@:2}" mv "$1" "$1.away" && echo "$1"; fi; }

case "$(uname -s)" in
  Darwin)
    for folder in /Applications "$HOME/Applications"; do
      for name in "Google Chrome" Chromium "Microsoft Edge" "Brave Browser" "Google Chrome for Testing" "Google Chrome Beta"; do
        away "$folder/$name.app" sudo
      done
    done
    ;;
  Linux)
    for folder in /opt/google/chrome /opt/google/chrome-beta /opt/microsoft/msedge /opt/brave.com/brave /usr/lib/chromium; do
      away "$folder" sudo
    done
    for name in google-chrome-stable google-chrome chromium chromium-browser microsoft-edge-stable microsoft-edge brave-browser brave; do
      if program=$(command -v "$name"); then away "$program" sudo; fi
    done
    # Ubuntu gives a browser that nobody has installed no sandbox.
    sudo sysctl -w kernel.apparmor_restrict_unprivileged_userns=0
    ;;
  *)
    for folder in "$PROGRAMFILES" "$(printenv 'ProgramFiles(x86)')" "$LOCALAPPDATA"; do
      for name in Google/Chrome/Application/chrome.exe Chromium/Application/chrome.exe Microsoft/Edge/Application/msedge.exe; do
        away "$(cygpath -u "$folder")/$name"
      done
    done
    ;;
esac
