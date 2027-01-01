#!/usr/bin/env bash
# Does what docs/agents.md says, on a Linux machine with a display and EmuFleet installed: from the setup to a tap in an
# app. Stops at the first command that does not do its work.
# Usage: scripts/run-guide.sh <app.apk> <text of a button> <text of its page> <folder for the screenshots>
set -euo pipefail

root=$(cd "$(dirname "$0")/.." && pwd)
apk=$(realpath "$1")
button=$2
page=$3
mkdir -p "$4"
cd "$4"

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
if emufleet call list_computer_apps; then fail "A call worked with the API off."; fi

step "Set up"
if emufleet setup; then fail "Setup ran without a yes to the license."; fi
emufleet setup --accept-licenses
emufleet api on
emufleet api status
emufleet check

step "Run an app"
id=$(emufleet call add_computer_app "$(jq -cn --arg apk "$apk" '{paths: [$apk]}')" | jq -er .app.id)
# The arguments of a tool: the app and the fields in $1.
on() { jq -cn --arg id "$id" "{app_id: \$id} + ${1:-null}"; }
control() { emufleet call control_computer_app "$(on "$1")"; }
emufleet call open_computer_app "$(on)"

step "Choose the phone"
emufleet call list_phone_models '{"maker": "Samsung"}' | jq -e '.models[] | select(.id == "samsung-galaxy-s24")'
emufleet call create_phone '{"model_id": "samsung-galaxy-s24", "name": "Test", "country": "DE"}'
second=$(emufleet call add_computer_app "$(jq -cn --arg apk "$apk" '{paths: [$apk], phone_id: "Test"}')" | jq -er .app.id)
emufleet call update_phone '{"phone_id": "Test", "device": {"battery": {"percent": 15}, "place": {"latitude": 48.14, "longitude": 11.58}}}'
emufleet call get_phone '{"phone_id": "Test", "groups": ["battery", "place"]}' | jq -e '.device.battery.percent == 15'
emufleet call remove_computer_app "$(jq -cn --arg id "$second" '{app_id: $id}')"

step "Control an app"
control '{action: "view_tree"}' | grep -F "$button"
emufleet call screenshot_computer_app "$(on)" | tee before.json
control "{action: \"tap\", arguments: {selector: \"text=$button\"}}"
control "{action: \"wait_for\", arguments: {selector: \"text~=$page\"}}"
control '{action: "wait_for_idle"}'
emufleet call screenshot_computer_app "$(on)" | tee after.json
for shot in before after; do
  jq -e '.image_base64 == null' $shot.json
  file "$(jq -er .path $shot.json)" | grep 'PNG image'
done
control '{action: "logs", arguments: {limit: 5}}'

step "PowerShell's form and a wrong call"
on | emufleet call open_computer_app -
if control '{action: "fly"}'; then fail "An action that there is not worked."; fi

step "HTTP and MCP"
token_file=$(emufleet api status --json | jq -er .token_file)
curl -fsS -H "Authorization: Bearer $(cat "$token_file")" "$(emufleet api status --json | jq -r .url)/v1/apps" |
  jq -e '.ready and (.apps | length == 1)'
mkdir -p "$HOME/.claude"
emufleet connect claude-code
jq -e '.mcpServers.emufleet' "$HOME/.claude.json" > /dev/null
emufleet connect | grep 'claude-code.*added'
emufleet connect claude-code --remove
printf '%s\n' \
  '{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-11-25","capabilities":{},"clientInfo":{"name":"guide","version":"1"}}}' \
  '{"jsonrpc":"2.0","method":"notifications/initialized"}' \
  '{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"list_computer_apps","arguments":{}}}' |
  emufleet-mcp | jq -c 'select(.id == 2) | .result.isError // false' | grep false

step "Close"
emufleet call close_computer_app "$(on)"
emufleet call list_computer_apps | jq -e '.apps[0].state == "stopped"'
emufleet api off
emufleet api status
echo "The guide works, in $SECONDS s."
