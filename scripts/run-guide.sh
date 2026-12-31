#!/usr/bin/env bash
# Does what docs/agents.md says, on a Linux machine with KVM, a display and EmuFleet installed: from
# the setup to a tap on a button. Stops at the first command that does not do its work.
# Usage: scripts/run-guide.sh <folder for the screenshots>
set -euo pipefail

root=$(cd "$(dirname "$0")/.." && pwd)
mkdir -p "$1"
cd "$1"

step() { printf '\n== %s (%s s)\n' "$1" "$SECONDS"; }
fail() {
  echo "$1" >&2
  exit 1
}

step "The guide is the one of this version"
emufleet --version
emufleet instructions | cmp - "$root/docs/agents.md"

step "check names what is missing"
if emufleet check; then fail "check found nothing to do before the setup."; fi
if emufleet call list_devices; then fail "A call worked with the API off."; fi

step "Setup"
if emufleet setup; then fail "Setup ran without a yes to the license."; fi
emufleet setup --accept-licenses
emufleet api on
emufleet api status
emufleet check

step "Start a device"
name=$(emufleet call list_devices | jq -er '.[0].display_name')
# The arguments of a tool: the device and the fields in $1.
on() {
  local fields="${1:-null}"
  jq -cn --arg name "$name" "{device_id: \$name} + $fields"
}
emufleet call start_device "$(on)" | jq -e '.status == "booting"'
emufleet call start_device "$(on)" | jq -e '.status == "booting" or .status == "running"'
emufleet call wait_for_boot "$(on '{timeout_seconds: 600}')" | jq -e '.status == "running"'

step "Tap a button by its text"
emufleet call launch_app "$(on '{package: "com.android.settings"}')"
emufleet call screenshot "$(on)" | tee before.json
# A slow machine can show "System UI isn't responding" over the app first.
tap_text() {
  for _ in $(seq 20); do
    if emufleet call tap "$(on "{text: \"$1\"}")"; then return; fi
    emufleet call tap "$(on '{text: "Wait"}')" || true
    sleep 3
  done
  fail "The text $1 was not tapped."
}
tap_text "Network & internet"
tap_text "Private DNS"
tap_text "Cancel"
emufleet call screenshot "$(on)" | tee after.json
for shot in before after; do
  jq -e '.image_base64 == null' $shot.json
  file "$(jq -er .path $shot.json)" | grep 'PNG image'
done

step "Install an app"
apk=$(emufleet call shell "$(on '{command: "pm path com.android.egg || pm path com.android.traceur"}')" | jq -er '.stdout | split("\n")[0] | ltrimstr("package:")')
emufleet call pull_file "$(on "{remote_path: \"$apk\", local_path: \"$PWD/app.apk\"}")"
emufleet call install_apk "$(on "{path: \"$PWD/app.apk\"}")"

step "PowerShell's form, the log and a wrong call"
on | emufleet call get_device - | jq -e '.status == "running"'
emufleet call logcat_tail "$(on '{lines: 5}')" | jq -e '.lines <= 5'
if emufleet call tap "$(on '{x: 5, y: 0}')"; then fail "A tap beside the screen worked."; fi

step "HTTP and MCP"
token_file=$(emufleet api status --json | jq -er .token_file)
curl -fsS -H "Authorization: Bearer $(cat "$token_file")" "$(emufleet api status --json | jq -r .url)/v1/devices" | jq -e length
mkdir -p "$HOME/.claude"
emufleet connect claude-code
jq -e '.mcpServers.emufleet' "$HOME/.claude.json" > /dev/null
emufleet connect | grep 'claude-code.*added'
emufleet connect claude-code --remove
printf '%s\n' \
  '{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-11-25","capabilities":{},"clientInfo":{"name":"guide","version":"1"}}}' \
  '{"jsonrpc":"2.0","method":"notifications/initialized"}' \
  '{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"list_devices","arguments":{}}}' |
  emufleet-mcp | jq -c 'select(.id == 2) | .result.isError // false' | grep false

step "Stop"
emufleet call stop_device "$(on)" | jq -e '.status != "running"'
emufleet api off
emufleet api status
echo "The guide works, in $SECONDS s."
