#!/usr/bin/env bash
# Runs a real Android app through EmuFleet on this computer, from an empty data folder to a removed app: the setup with
# its download from Google, an app in a window, a second copy beside it, an app with a web page on a computer without a
# browser, two Appium sessions at the same time, and pictures of the app and of the whole screen. Stops at the first step
# that does not do its work.
# `appium` with its UiAutomator2 driver, `adb`, `jq` and `node` have to be in the search path.
# Usage: scripts/run-apps.sh <emufleet-mcp program> <app.apk> <app with a web page.apk> <folder for the pictures>
set -euo pipefail

cli=$1
apk=$2
web=$3
out=$4
mkdir -p "$out"
scripts=$(cd "$(dirname "$0")" && pwd)
# The programs of Windows need their own form of a path.
native() { if command -v cygpath > /dev/null; then cygpath -m "$1"; else printf '%s\n' "$1"; fi; }
whole() { native "$(cd "$(dirname "$1")" && pwd)/$(basename "$1")"; }
apk=$(whole "$apk")
web=$(whole "$web")
out=$(cd "$out" && pwd)
cd "$out"

step() { printf '\n== %s (%s s)\n' "$1" "$SECONDS"; }
fail() {
  echo "$1" >&2
  exit 1
}
call() { "$cli" call "$@"; }
screen() {
  case "$(uname -s)" in
    Darwin) screencapture -x "$out/$1.png" ;;
    Linux) import -window root "$out/$1.png" ;;
    *)
      powershell.exe -NoProfile -Command "
        Add-Type -AssemblyName System.Windows.Forms, System.Drawing
        \$area = [Windows.Forms.SystemInformation]::VirtualScreen
        \$picture = New-Object Drawing.Bitmap \$area.Width, \$area.Height
        [Drawing.Graphics]::FromImage(\$picture).CopyFromScreen(\$area.Location, [Drawing.Point]::Empty, \$area.Size)
        \$picture.Save('$(native "$out/$1.png")')"
      ;;
  esac
}
# Waits until a filter of jq is true for the list of apps.
until_apps() {
  local limit=$((SECONDS + $2)) list
  while true; do
    list=$(call list_computer_apps)
    if jq -e "$1" <<< "$list" > /dev/null; then return; fi
    if jq -e '.setup.state == "failed"' <<< "$list" > /dev/null; then fail "$list"; fi
    if [ "$SECONDS" -gt "$limit" ]; then fail "Not in time: $1. The last answer: $list"; fi
    sleep 3
  done
}
on() { jq -cn --arg id "$id" "{app_id: \$id} + ${1:-null}"; }

step "Start"
"$cli" api on
call list_computer_apps | jq -e '.ready == false and (.apps | length) == 0'
sleep 5
screen first-run

step "Setup"
if call set_up_computer_apps '{"accept_license": false}'; then fail "Setup ran without a yes to the license."; fi
call set_up_computer_apps '{"accept_license": true}'
until_apps '.ready' 1200

step "Add and open"
id=$(call add_computer_app "$(jq -cn --arg apk "$apk" '{paths: [$apk]}')" | jq -er '.app.id')
call open_computer_app "$(on)"
until_apps '[.apps[] | select(.state == "running")] | length == 1' 60
call control_computer_app "$(on '{action: "wait_for", arguments: {selector: "text~=solo play", timeout_ms: 30000}}')"
call screenshot_computer_app "$(on)" | jq -er .path
screen app-open

step "Use it"
call control_computer_app "$(on '{action: "tap", arguments: {selector: "text~=about"}}')"
call control_computer_app "$(on '{action: "wait_for_idle"}')"
call screenshot_computer_app "$(on)" | jq -er .path

step "A second copy"
first=$id
id=$(call duplicate_computer_app "$(on)" | jq -er .id)
call open_computer_app "$(on)"
until_apps '[.apps[] | select(.state == "running")] | length == 2' 60
sleep 3
screen two-copies
call remove_computer_app "$(on)"
id=$first

step "Close, open again and remove"
call close_computer_app "$(on)"
until_apps '[.apps[] | select(.state == "stopped")] | length == 1' 30
call open_computer_app "$(on)"
until_apps '[.apps[] | select(.state == "running")] | length == 1' 60
call close_computer_app "$(on)"
call remove_computer_app "$(on)"
until_apps '(.apps | length) == 0' 30

step "An app with a web page, without a browser"
"$scripts/hide-browsers.sh"
id=$(call add_computer_app "$(jq -cn --arg apk "$web" '{paths: [$apk]}')" | jq -er '.app.id')
call open_computer_app "$(on)"
# EmuFleet closes the app, gets the browser and opens the app again, with no other call.
limit=$((SECONDS + 300))
until ls -d "$EMUFLEET_DATA_DIR"/compat/browsers/chrome-*; do
  if [ "$SECONDS" -gt "$limit" ]; then fail "No browser came: $(call list_computer_apps)"; fi
  sleep 2
done
until_apps '.setup.state == "done" and ([.apps[] | select(.state == "running")] | length == 1)' 90
call control_computer_app "$(on '{action: "wait_for", arguments: {selector: "text=New sphere", timeout_ms: 60000}}')"
call control_computer_app "$(on '{action: "tap", arguments: {selector: "text=Help and settings"}}')"
call screenshot_computer_app "$(on)" | jq -er .path
screen web-app
call close_computer_app "$(on)"
call remove_computer_app "$(on)"

step "Two Appium sessions at the same time"
first=$(call add_computer_app "$(jq -cn --arg apk "$apk" '{paths: [$apk]}')" | jq -er '.app.id')
id=$first
second=$(call duplicate_computer_app "$(on)" | jq -er .id)
appium --address 127.0.0.1 --log-level warn > "$out/appium.txt" 2>&1 &
server=$!
trap 'kill "$server" || true' EXIT
sessions=()
for id in "$first" "$second"; do
  address=$(call update_computer_app "$(on '{adb: true}')" | jq -er .adbAddress)
  call open_computer_app "$(on)"
  adb connect "$address"
  adb devices | grep "$address.*device"
  node "$(native "$scripts/appium-session.mjs")" "$address" ABOUT "Noah Stanford" "$((8200 + ${#sessions[@]}))" "$(native "$out/appium-$id.png")" &
  sessions+=($!)
done
for session in "${sessions[@]}"; do wait "$session"; done
kill "$server"
trap - EXIT
call update_computer_app "$(on '{adb: false}')" | jq -e '.adbAddress == null'
for id in "$first" "$second"; do call remove_computer_app "$(on)"; done
"$cli" api off
echo "Apps work, in $SECONDS s."
