//! Every test runs over a temporary home given to the code as a
//! [`ClientEnv`]. Nothing reads or writes the real home folder.

use super::clients::{self, CLIENTS, ClientSpec, Transport};
use super::document::Document;
use super::entry::{SERVER_NAME, Target};
use super::env::{ClientEnv, Platform};
use super::examples;
use super::*;
use serde_json::{Value, json};
use std::fs;
use std::path::{Path, PathBuf};

pub(super) const PORT: u16 = 47321;
pub(super) const TOKEN: &str = "tok_current";
pub(super) const BRIDGE: &str = "/opt/EmuFleet/emufleet-mcp";

pub(super) fn target() -> Target {
  Target {
    port: PORT,
    token: Some(TOKEN.to_string()),
    command: BRIDGE.to_string(),
    args: Vec::new(),
    bridge_only: false,
    bridge_problem: None,
  }
}

pub(super) fn with_token(token: &str) -> Target {
  Target {
    token: Some(token.to_string()),
    ..target()
  }
}

pub(super) fn url() -> String {
  format!("http://127.0.0.1:{PORT}/mcp")
}

pub(super) struct Home {
  _dir: tempfile::TempDir,
  pub(super) env: ClientEnv,
}

pub(super) fn home(platform: Platform) -> Home {
  let dir = tempfile::tempdir().expect("tempdir");
  let env = ClientEnv::at(platform, dir.path().join("home"));
  fs::create_dir_all(&env.home).expect("home");
  Home { _dir: dir, env }
}

pub(super) fn spec(id: &str) -> &'static ClientSpec {
  clients::spec(id).unwrap_or_else(|| panic!("no client {id}"))
}

pub(super) fn path_of(env: &ClientEnv, id: &str) -> PathBuf {
  clients::config_path(env, spec(id))
}

/// Make the client look installed.
pub(super) fn install(env: &ClientEnv, id: &str) {
  let path = path_of(env, id);
  fs::create_dir_all(path.parent().expect("parent")).expect("config folder");
  if id == "claude-code" {
    fs::create_dir_all(env.home.join(".claude")).expect("claude folder");
  }
  assert!(clients::detected(env, spec(id)), "{id} is not detected");
}

pub(super) fn write_file(path: &Path, text: &str) {
  fs::create_dir_all(path.parent().expect("parent")).expect("folder");
  fs::write(path, text).expect("write");
}

pub(super) fn read(path: &Path) -> String {
  fs::read_to_string(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

/// EmuFleet's entry in the client's file, as plain JSON.
pub(super) fn entry_of(env: &ClientEnv, id: &str) -> Value {
  let spec = spec(id);
  let path = clients::config_path(env, spec);
  let document = Document::parse(&read(&path), spec.format).expect("parses");
  let mut at = spec.servers.to_vec();
  at.push(SERVER_NAME);
  document
    .value_at(&at)
    .unwrap_or_else(|| panic!("{id} has no {SERVER_NAME} entry"))
}

pub(super) fn status(env: &ClientEnv, id: &str, target: &Target) -> ClientStatus {
  status_in(env, spec(id), target)
}

/// The entry each client gets, with its exact key names.
fn expected_entry(id: &str) -> Value {
  let url = url();
  let auth = json!({ "Authorization": format!("Bearer {TOKEN}") });
  match id {
    "claude-desktop" => json!({ "command": BRIDGE }),
    "fx" => json!({ "type": "stdio", "command": BRIDGE }),
    "antigravity" | "windsurf" => json!({ "serverUrl": url, "headers": auth }),
    "amp" | "cursor" | "grok-build" | "junie" | "kiro" | "lm-studio" | "mastracode" | "pi"
    | "warp" => json!({ "url": url, "headers": auth }),
    "qwen-code" => json!({ "httpUrl": url, "headers": auth }),
    "cline" | "cline-cli" => {
      json!({ "url": url, "type": "streamableHttp", "disabled": false, "headers": auth })
    }
    "kimi-code" => json!({ "transport": "http", "url": url, "headers": auth }),
    "github-copilot-cli" => {
      json!({ "type": "http", "url": url, "tools": ["*"], "headers": auth })
    }
    "zed" => json!({ "source": "custom", "type": "http", "url": url, "headers": auth }),
    "opencode" | "kilo-code" => {
      json!({ "type": "remote", "url": url, "enabled": true, "headers": auth })
    }
    "goose" => json!({
      "name": "emufleet",
      "description": "Android emulators managed by EmuFleet",
      "type": "streamable_http",
      "uri": url,
      "headers": auth,
      "enabled": true,
      "timeout": 300,
    }),
    "codex" => json!({ "url": url, "http_headers": auth }),
    "factory" => json!({ "type": "http", "url": url, "headers": auth, "disabled": false }),
    "augment" | "claude-code" | "continue" | "crush" | "gemini-cli" | "mcporter" | "vscode" => {
      json!({ "type": "http", "url": url, "headers": auth })
    }
    other => panic!("no expected entry for {other}"),
  }
}

#[test]
fn the_registry_lists_every_client_once() {
  let mut ids: Vec<&str> = CLIENTS.iter().map(|spec| spec.id).collect();
  let count = ids.len();
  ids.sort_unstable();
  ids.dedup();
  assert_eq!(ids.len(), count, "duplicate ids");
  for id in [
    "claude-desktop",
    "claude-code",
    "cursor",
    "vscode",
    "windsurf",
    "zed",
    "cline",
    "cline-cli",
    "codex",
    "fx",
    "gemini-cli",
    "github-copilot-cli",
    "goose",
    "grok-build",
    "antigravity",
    "kilo-code",
    "kimi-code",
    "kiro",
    "opencode",
    "mcporter",
    "pi",
    "mastracode",
    "lm-studio",
    "qwen-code",
    "crush",
    "amp",
    "factory",
    "continue",
    "augment",
    "warp",
    "junie",
  ] {
    assert!(clients::spec(id).is_some(), "{id} is missing");
  }
  assert_eq!(count, 31);
}

#[test]
fn every_client_resolves_on_every_platform_and_none_is_detected_in_an_empty_home() {
  for platform in [Platform::MacOs, Platform::Linux, Platform::Windows] {
    let home = home(platform);
    for spec in CLIENTS {
      let path = clients::config_path(&home.env, spec);
      assert!(path.starts_with(&home.env.home), "{}: {path:?}", spec.id);
      assert!(
        !clients::detected(&home.env, spec),
        "{} is detected in an empty home",
        spec.id
      );
    }
  }
}

#[test]
fn paths_per_platform() {
  let cases: &[(Platform, &str, &str)] = &[
    (
      Platform::MacOs,
      "claude-desktop",
      "Library/Application Support/Claude/claude_desktop_config.json",
    ),
    (
      Platform::Linux,
      "claude-desktop",
      ".config/Claude/claude_desktop_config.json",
    ),
    (
      Platform::Windows,
      "claude-desktop",
      "AppData/Roaming/Claude/claude_desktop_config.json",
    ),
    (
      Platform::MacOs,
      "vscode",
      "Library/Application Support/Code/User/mcp.json",
    ),
    (Platform::Linux, "vscode", ".config/Code/User/mcp.json"),
    (
      Platform::Windows,
      "vscode",
      "AppData/Roaming/Code/User/mcp.json",
    ),
    (
      Platform::MacOs,
      "cline",
      "Library/Application Support/Code/User/globalStorage/saoudrizwan.claude-dev/settings/cline_mcp_settings.json",
    ),
    (
      Platform::MacOs,
      "zed",
      "Library/Application Support/Zed/settings.json",
    ),
    (Platform::Linux, "zed", ".config/zed/settings.json"),
    (
      Platform::Windows,
      "zed",
      "AppData/Roaming/Zed/settings.json",
    ),
    (Platform::MacOs, "goose", ".config/goose/config.yaml"),
    (
      Platform::Windows,
      "goose",
      "AppData/Roaming/Block/goose/config/config.yaml",
    ),
    (Platform::Windows, "claude-code", ".claude.json"),
    (Platform::Windows, "codex", ".codex/config.toml"),
    (Platform::MacOs, "cursor", ".cursor/mcp.json"),
    (
      Platform::MacOs,
      "windsurf",
      ".codeium/windsurf/mcp_config.json",
    ),
    (
      Platform::MacOs,
      "antigravity",
      ".gemini/config/mcp_config.json",
    ),
    (Platform::MacOs, "gemini-cli", ".gemini/settings.json"),
    (
      Platform::MacOs,
      "github-copilot-cli",
      ".copilot/mcp-config.json",
    ),
    (Platform::MacOs, "grok-build", ".grok/config.toml"),
    (Platform::Windows, "kilo-code", ".config/kilo/kilo.json"),
    (Platform::MacOs, "kimi-code", ".kimi-code/mcp.json"),
    (Platform::MacOs, "kiro", ".kiro/settings/mcp.json"),
    (
      Platform::Windows,
      "opencode",
      ".config/opencode/opencode.jsonc",
    ),
    (Platform::MacOs, "mcporter", ".mcporter/mcporter.json"),
    (Platform::MacOs, "pi", ".pi/agent/mcp.json"),
    (Platform::MacOs, "mastracode", ".mastracode/mcp.json"),
    (Platform::MacOs, "fx", ".fx/mcp.json"),
    (Platform::Windows, "lm-studio", ".lmstudio/mcp.json"),
    (Platform::Windows, "warp", ".warp/.mcp.json"),
    (Platform::MacOs, "qwen-code", ".qwen/settings.json"),
    (Platform::Windows, "crush", ".config/crush/crush.json"),
    (Platform::Windows, "amp", ".config/amp/settings.json"),
    (Platform::MacOs, "factory", ".factory/mcp.json"),
    (
      Platform::MacOs,
      "continue",
      ".continue/mcpServers/emufleet.json",
    ),
    (Platform::MacOs, "augment", ".augment/settings.json"),
    (Platform::MacOs, "junie", ".junie/mcp/mcp.json"),
    (
      Platform::Linux,
      "cline-cli",
      ".cline/data/settings/cline_mcp_settings.json",
    ),
  ];
  for (platform, id, relative) in cases {
    let home = home(*platform);
    assert_eq!(
      path_of(&home.env, id),
      home.env.home.join(relative),
      "{id} on {platform:?}"
    );
  }
}

#[test]
fn environment_variables_move_the_files_where_the_client_honours_them() {
  let dir = tempfile::tempdir().expect("tempdir");
  let root = dir.path();
  let env = ClientEnv::at(Platform::Linux, root.join("home"))
    .with("XDG_CONFIG_HOME", root.join("xdg"))
    .with("CODEX_HOME", root.join("codex"))
    .with("GROK_HOME", root.join("grok"))
    .with("KIMI_CODE_HOME", root.join("kimi"))
    .with("CLINE_DIR", root.join("cline"))
    .with("COPILOT_HOME", root.join("copilot"))
    .with("PI_CODING_AGENT_DIR", root.join("pi"))
    .with("CLAUDE_CONFIG_DIR", root.join("claude"))
    .with("KIRO_HOME", root.join("kiro"))
    .with("QWEN_HOME", root.join("qwen"))
    .with("CONTINUE_GLOBAL_DIR", root.join("continue"))
    .with("CRUSH_GLOBAL_CONFIG", root.join("crush"));
  let cases: &[(&str, PathBuf)] = &[
    ("codex", root.join("codex/config.toml")),
    ("grok-build", root.join("grok/config.toml")),
    ("kimi-code", root.join("kimi/mcp.json")),
    (
      "cline-cli",
      root.join("cline/data/settings/cline_mcp_settings.json"),
    ),
    ("github-copilot-cli", root.join("copilot/mcp-config.json")),
    ("pi", root.join("pi/mcp.json")),
    ("claude-code", root.join("claude/.claude.json")),
    ("kiro", root.join("kiro/settings/mcp.json")),
    ("qwen-code", root.join("qwen/settings.json")),
    ("continue", root.join("continue/mcpServers/emufleet.json")),
    ("crush", root.join("crush/crush.json")),
    ("vscode", root.join("xdg/Code/User/mcp.json")),
    ("zed", root.join("xdg/zed/settings.json")),
    ("goose", root.join("xdg/goose/config.yaml")),
    ("kilo-code", root.join("xdg/kilo/kilo.json")),
    (
      "claude-desktop",
      root.join("xdg/Claude/claude_desktop_config.json"),
    ),
    // These ignore XDG_CONFIG_HOME.
    (
      "opencode",
      root.join("home/.config/opencode/opencode.jsonc"),
    ),
    ("amp", root.join("home/.config/amp/settings.json")),
  ];
  for (id, expected) in cases {
    assert_eq!(&path_of(&env, id), expected, "{id}");
  }

  let mac =
    ClientEnv::at(Platform::MacOs, root.join("home")).with("XDG_CONFIG_HOME", root.join("xdg"));
  assert_eq!(
    path_of(&mac, "goose"),
    root.join("home/.config/goose/config.yaml"),
    "Goose on macOS ignores XDG_CONFIG_HOME"
  );
  let windows =
    ClientEnv::at(Platform::Windows, root.join("home")).with("APPDATA", root.join("roaming"));
  assert_eq!(
    path_of(&windows, "vscode"),
    root.join("roaming/Code/User/mcp.json")
  );
  assert_eq!(
    path_of(&windows, "goose"),
    root.join("roaming/Block/goose/config/config.yaml")
  );
}

#[test]
fn jsonc_spellings_are_used_when_they_exist() {
  let home = home(Platform::Linux);
  let env = &home.env;
  let opencode = env.home.join(".config/opencode");
  write_file(&opencode.join("opencode.json"), "{}");
  assert_eq!(path_of(env, "opencode"), opencode.join("opencode.json"));
  write_file(&opencode.join("opencode.jsonc"), "{}");
  assert_eq!(path_of(env, "opencode"), opencode.join("opencode.jsonc"));
  let amp = env.home.join(".config/amp");
  write_file(&amp.join("settings.jsonc"), "{}");
  assert_eq!(path_of(env, "amp"), amp.join("settings.jsonc"));
}

#[test]
fn detection_follows_each_clients_folder() {
  let home = home(Platform::MacOs);
  let env = &home.env;
  // Gemini CLI alone must not make Antigravity look installed.
  fs::create_dir_all(env.home.join(".gemini")).expect("mkdir");
  assert!(clients::detected(env, spec("gemini-cli")));
  assert!(!clients::detected(env, spec("antigravity")));
  fs::create_dir_all(env.home.join(".gemini/config")).expect("mkdir");
  assert!(clients::detected(env, spec("antigravity")));
  // Claude Code is detected by its folder, not by the file beside it.
  write_file(&env.home.join(".claude.json"), "{}");
  assert!(!clients::detected(env, spec("claude-code")));
  fs::create_dir_all(env.home.join(".claude")).expect("mkdir");
  assert!(clients::detected(env, spec("claude-code")));
}

#[test]
fn add_update_and_remove_work_for_every_client() {
  for platform in [Platform::MacOs, Platform::Linux, Platform::Windows] {
    let home = home(platform);
    let env = &home.env;
    let now = target();
    for spec in CLIENTS {
      let id = spec.id;
      install(env, id);
      let path = path_of(env, id);

      let added = add_in(env, id, &now).unwrap_or_else(|e| panic!("{id}: {e}"));
      assert!(added.connected && added.current, "{id}: {added:?}");
      assert_eq!(entry_of(env, id), expected_entry(id), "{id}");

      // Adding again changes nothing.
      let first = read(&path);
      add_in(env, id, &now).expect("second add");
      assert_eq!(read(&path), first, "{id}: a second add rewrote the file");

      // A new token (or a moved bridge) makes the entry stale until updated.
      let next = Target {
        token: Some("tok_next".to_string()),
        command: "/new/place/emufleet-mcp".to_string(),
        ..target()
      };
      let stale = status(env, id, &next);
      assert!(stale.connected && !stale.current, "{id}: {stale:?}");
      let updated = update_in(env, id, &next).unwrap_or_else(|e| panic!("{id}: {e}"));
      assert!(updated.current, "{id}: {updated:?}");
      let text = read(&path);
      match spec.transport {
        Transport::Http => {
          assert!(text.contains("tok_next"), "{id}: {text}");
          assert!(!text.contains(TOKEN), "{id} kept the old token: {text}");
        }
        Transport::Stdio => {
          assert!(text.contains("/new/place/emufleet-mcp"), "{id}: {text}");
          assert!(!text.contains(BRIDGE), "{id} kept the old bridge: {text}");
        }
      }

      let removed = remove_in(env, id, &next).unwrap_or_else(|e| panic!("{id}: {e}"));
      assert!(!removed.connected, "{id}: {removed:?}");
      if spec.own_file {
        assert!(!path.exists(), "{id}: its own file stays after a remove");
      } else {
        assert!(!read(&path).contains(SERVER_NAME), "{id}: {}", read(&path));
      }
    }
  }
}

#[test]
fn a_client_that_is_not_installed_gets_no_file() {
  let home = home(Platform::Linux);
  for spec in CLIENTS {
    let error = add_in(&home.env, spec.id, &target()).expect_err(spec.id);
    assert!(error.contains("not installed"), "{}: {error}", spec.id);
    assert!(!path_of(&home.env, spec.id).exists(), "{}", spec.id);
  }
  let update = update_in(&home.env, "cursor", &target()).expect_err("update");
  assert!(update.contains("does not have EmuFleet"), "{update}");
}

#[test]
fn jsonc_comments_order_indentation_and_trailing_commas_survive() {
  let home = home(Platform::MacOs);
  let env = &home.env;
  let path = path_of(env, "zed");
  let original = "// Zed settings\n{\n    \"theme\": \"One Dark\",\n    /* keep me */\n    \"context_servers\": {\n        \"other\": { \"command\": \"x\", },\n    },\n    \"vim_mode\": true,\n}\n";
  write_file(&path, original);

  add_in(env, "zed", &target()).expect("add");
  let text = read(&path);
  assert!(text.starts_with("// Zed settings\n"), "{text}");
  assert!(text.contains("/* keep me */"));
  assert!(text.contains("\n    \"vim_mode\": true,\n"));
  assert!(text.contains("\"other\": { \"command\": \"x\", }"));
  assert!(
    text.contains("\n        \"emufleet\": {\n            \"source\": \"custom\","),
    "the entry uses the file's indent: {text}"
  );

  remove_in(env, "zed", &target()).expect("remove");
  let text = read(&path);
  assert!(text.starts_with("// Zed settings\n"));
  assert!(text.contains("/* keep me */"));
  assert!(text.contains("\"other\": { \"command\": \"x\", }"));
  assert!(!text.contains(SERVER_NAME));
}

#[test]
fn a_large_json_file_keeps_its_unrelated_keys_in_order() {
  let home = home(Platform::Linux);
  let env = &home.env;
  install(env, "claude-code");
  let path = path_of(env, "claude-code");
  write_file(
    &path,
    "{\n  \"zeta\": 1,\n  \"projects\": {\"/a\": {\"allowedTools\": []}},\n  \"alpha\": \"b\"\n}\n",
  );
  add_in(env, "claude-code", &target()).expect("add");
  let text = read(&path);
  let zeta = text.find("\"zeta\"").expect("zeta");
  let projects = text.find("\"projects\"").expect("projects");
  let alpha = text.find("\"alpha\"").expect("alpha");
  let servers = text.find("\"mcpServers\"").expect("servers");
  assert!(
    zeta < projects && projects < alpha && alpha < servers,
    "{text}"
  );
  assert!(text.contains("{\"/a\": {\"allowedTools\": []}}"));
}

#[test]
fn toml_comments_and_table_order_survive() {
  let home = home(Platform::Linux);
  let env = &home.env;
  let path = path_of(env, "codex");
  write_file(
    &path,
    "# codex config\nmodel = \"o3\"\n\n[projects.\"/tmp/x\"]\ntrust_level = \"trusted\"\n\n[mcp_servers.other]\ncommand = \"npx\"\n",
  );
  add_in(env, "codex", &target()).expect("add");
  let text = read(&path);
  assert!(
    text.starts_with("# codex config\nmodel = \"o3\"\n"),
    "{text}"
  );
  let projects = text.find("[projects.\"/tmp/x\"]").expect("projects");
  let other = text.find("[mcp_servers.other]").expect("other");
  let ours = text.find("[mcp_servers.emufleet]").expect("ours");
  assert!(projects < other && other < ours, "{text}");
  assert!(
    !text.contains("\n[mcp_servers]\n"),
    "no bare header: {text}"
  );
  assert!(text.contains(&format!(
    "http_headers = {{ Authorization = \"Bearer {TOKEN}\" }}"
  )));

  remove_in(env, "codex", &target()).expect("remove");
  let text = read(&path);
  assert!(text.starts_with("# codex config\n"));
  assert!(text.contains("[mcp_servers.other]\ncommand = \"npx\"\n"));
  assert!(!text.contains(SERVER_NAME));
}

#[test]
fn yaml_keeps_other_extensions_and_their_order() {
  let home = home(Platform::Linux);
  let env = &home.env;
  let path = path_of(env, "goose");
  write_file(
    &path,
    "GOOSE_PROVIDER: openai\nextensions:\n  zeta:\n    enabled: true\n    type: builtin\n  alpha:\n    enabled: false\n    type: builtin\n",
  );
  add_in(env, "goose", &target()).expect("add");
  let text = read(&path);
  let provider = text.find("GOOSE_PROVIDER: openai").expect("provider");
  let zeta = text.find("zeta:").expect("zeta");
  let alpha = text.find("alpha:").expect("alpha");
  let ours = text.find("emufleet:").expect("ours");
  assert!(provider < zeta && zeta < alpha && alpha < ours, "{text}");

  remove_in(env, "goose", &target()).expect("remove");
  let text = read(&path);
  assert!(text.contains("zeta:") && text.contains("alpha:"));
  assert!(!text.contains(SERVER_NAME));
}

#[test]
fn a_file_that_does_not_parse_is_left_untouched() {
  let home = home(Platform::Linux);
  let env = &home.env;
  let cases = [
    ("cursor", "{ \"mcpServers\": { \"a\": }"),
    ("codex", "[mcp_servers\nbroken = "),
    ("goose", "extensions:\n  - [unclosed\n"),
  ];
  for (id, broken) in cases {
    let path = path_of(env, id);
    write_file(&path, broken);
    for result in [add_in(env, id, &target()), remove_in(env, id, &target())] {
      let error = result.expect_err(id);
      assert!(error.contains("did not change it"), "{id}: {error}");
      assert!(error.contains(&env.display(&path)), "{id}: {error}");
    }
    assert_eq!(read(&path), broken, "{id} was rewritten");
    let status = status(env, id, &target());
    assert!(
      !status.connected && status.error.is_some(),
      "{id}: {status:?}"
    );
  }
}

#[test]
fn a_broken_file_that_names_emufleet_reads_as_stale_and_fails_its_refresh() {
  let home = home(Platform::Linux);
  let env = &home.env;
  let path = path_of(env, "cursor");
  let broken = format!(
    "{{ \"mcpServers\": {{ \"emufleet\": {{ \"url\": \"{}\" }}",
    url()
  );
  write_file(&path, &broken);
  let status = status(env, "cursor", &target());
  assert!(status.connected && !status.current && status.error.is_some());
  let (updated, failed) = refresh_in(env, &target());
  assert!(updated.is_empty());
  assert_eq!(failed.len(), 1);
  assert_eq!(failed[0].id, "cursor");
  assert_eq!(read(&path), broken);
}

#[test]
fn containers_that_are_not_maps_are_refused() {
  let home = home(Platform::Linux);
  let env = &home.env;
  let path = path_of(env, "cursor");
  for content in ["[1, 2]", "{ \"mcpServers\": \"nope\" }"] {
    write_file(&path, content);
    assert!(add_in(env, "cursor", &target()).is_err(), "{content}");
    assert_eq!(read(&path), content);
  }
}

#[test]
fn rotation_updates_the_connected_clients_and_nothing_else() {
  let home = home(Platform::Linux);
  let env = &home.env;
  let old = with_token("tok_old");
  for spec in CLIENTS {
    install(env, spec.id);
    add_in(env, spec.id, &old).unwrap_or_else(|e| panic!("{}: {e}", spec.id));
  }
  remove_in(env, "cursor", &old).expect("remove");
  // Another app's local server in a client without EmuFleet.
  remove_in(env, "vscode", &old).expect("remove");
  let vscode = path_of(env, "vscode");
  let foreign =
    "{\"servers\": {\"other\": {\"type\": \"http\", \"url\": \"http://127.0.0.1:3000/mcp\"}}}\n";
  write_file(&vscode, foreign);

  let new = with_token("tok_new");
  let (updated, failed) = refresh_in(env, &new);
  assert!(failed.is_empty(), "{failed:?}");
  let mut expected: Vec<String> = CLIENTS
    .iter()
    .filter(|spec| spec.transport == Transport::Http)
    .map(|spec| spec.id.to_string())
    .filter(|id| id != "cursor" && id != "vscode")
    .collect();
  let mut updated_sorted = updated.clone();
  updated_sorted.sort();
  expected.sort();
  assert_eq!(
    updated_sorted, expected,
    "only stale HTTP clients are written"
  );

  for spec in CLIENTS {
    let status = status(env, spec.id, &new);
    match spec.id {
      "cursor" | "vscode" => assert!(!status.connected, "{}", spec.id),
      _ => {
        assert!(
          status.connected && status.current,
          "{}: {status:?}",
          spec.id
        );
        assert!(
          !read(&path_of(env, spec.id)).contains("tok_old"),
          "{}",
          spec.id
        );
      }
    }
  }
  assert_eq!(read(&vscode), foreign, "a foreign server is not touched");
}

#[test]
fn a_port_change_is_followed_by_token() {
  let home = home(Platform::Linux);
  let env = &home.env;
  install(env, "cursor");
  add_in(env, "cursor", &target()).expect("add");
  let moved = Target {
    port: 50000,
    ..target()
  };
  let stale = status(env, "cursor", &moved);
  assert!(stale.connected && !stale.current, "{stale:?}");
  let (updated, _) = refresh_in(env, &moved);
  assert_eq!(updated, vec!["cursor".to_string()]);
  assert_eq!(
    entry_of(env, "cursor")["url"],
    json!("http://127.0.0.1:50000/mcp")
  );
}

#[test]
fn renamed_entries_are_kept_under_their_name_and_removed_with_ours() {
  let home = home(Platform::Linux);
  let env = &home.env;
  let path = path_of(env, "cursor");
  write_file(
    &path,
    &format!(
      "{{\"mcpServers\": {{\"github\": {{\"url\": \"https://api.githubcopilot.com/mcp/\"}}, \"phones\": {{\"url\": \"{}\", \"headers\": {{\"Authorization\": \"Bearer tok_old\"}}}}, \"local\": {{\"url\": \"http://localhost:3000/mcp\"}}}}}}",
      url()
    ),
  );
  let stale = status(env, "cursor", &target());
  assert!(stale.connected && !stale.current, "{stale:?}");
  update_in(env, "cursor", &target()).expect("update");
  let text = read(&path);
  assert!(!text.contains("\"emufleet\""), "updated in place: {text}");
  assert!(text.contains(&format!("Bearer {TOKEN}")));
  assert!(status(env, "cursor", &target()).current);

  remove_in(env, "cursor", &target()).expect("remove");
  let text = read(&path);
  assert!(
    text.contains("\"github\"") && text.contains("\"local\""),
    "{text}"
  );
  assert!(!text.contains("\"phones\""), "{text}");

  // Nothing of ours left: a remove does not rewrite the file.
  let before = read(&path);
  remove_in(env, "cursor", &target()).expect("remove again");
  assert_eq!(read(&path), before);
}

#[test]
fn stdio_entries_point_at_the_bridge() {
  let home = home(Platform::MacOs);
  let env = &home.env;
  install(env, "claude-desktop");
  let app = Target {
    command: "/Applications/EmuFleet.app/Contents/MacOS/emufleet".to_string(),
    args: vec!["--mcp-stdio".to_string()],
    ..target()
  };
  add_in(env, "claude-desktop", &app).expect("add");
  assert_eq!(
    entry_of(env, "claude-desktop"),
    json!({ "command": app.command, "args": ["--mcp-stdio"] })
  );
  assert!(!read(&path_of(env, "claude-desktop")).contains(TOKEN));
  // The bridge reads the token itself: a new token leaves it current.
  let rotated = Target {
    token: Some("tok_other".to_string()),
    ..app.clone()
  };
  assert!(status(env, "claude-desktop", &rotated).current);
  // The same app at a new path is still EmuFleet, and stale.
  let moved = Target {
    command: "/Users/me/Applications/EmuFleet.app/Contents/MacOS/emufleet".to_string(),
    ..app
  };
  let stale = status(env, "claude-desktop", &moved);
  assert!(stale.connected && !stale.current, "{stale:?}");
}

#[cfg(unix)]
#[test]
fn files_that_hold_the_token_are_owner_only() {
  use std::os::unix::fs::PermissionsExt;
  let mode = |path: &Path| fs::metadata(path).expect("stat").permissions().mode() & 0o777;
  let home = home(Platform::Linux);
  let env = &home.env;

  install(env, "cursor");
  add_in(env, "cursor", &target()).expect("add");
  assert_eq!(mode(&path_of(env, "cursor")), 0o600);

  let vscode = path_of(env, "vscode");
  write_file(&vscode, "{}");
  fs::set_permissions(&vscode, fs::Permissions::from_mode(0o644)).expect("chmod");
  add_in(env, "vscode", &target()).expect("add");
  assert_eq!(mode(&vscode), 0o600);
  assert!(
    !vscode
      .parent()
      .expect("parent")
      .join(".mcp.json.emufleet-tmp")
      .exists()
  );

  // A stdio entry holds no token: the file keeps its bits.
  let desktop = path_of(env, "claude-desktop");
  write_file(&desktop, "{}");
  fs::set_permissions(&desktop, fs::Permissions::from_mode(0o644)).expect("chmod");
  add_in(env, "claude-desktop", &target()).expect("add");
  assert_eq!(mode(&desktop), 0o644);

  // fx wants its file and folder private either way.
  install(env, "fx");
  add_in(env, "fx", &target()).expect("add");
  let fx = path_of(env, "fx");
  assert_eq!(mode(&fx), 0o600);
  assert_eq!(mode(fx.parent().expect("parent")), 0o700);
}

#[cfg(unix)]
#[test]
fn a_linked_config_stays_linked() {
  let home = home(Platform::Linux);
  let env = &home.env;
  let real = env.home.join("dotfiles/cursor-mcp.json");
  write_file(&real, "{\"mcpServers\": {}}\n");
  let path = path_of(env, "cursor");
  fs::create_dir_all(path.parent().expect("parent")).expect("mkdir");
  std::os::unix::fs::symlink(&real, &path).expect("symlink");
  add_in(env, "cursor", &target()).expect("add");
  assert!(
    fs::symlink_metadata(&path)
      .expect("stat")
      .file_type()
      .is_symlink()
  );
  assert!(read(&real).contains(TOKEN));
}

#[test]
fn strict_json_clients_get_plain_json() {
  let home = home(Platform::Linux);
  let env = &home.env;
  for id in ["github-copilot-cli", "crush"] {
    let path = path_of(env, id);
    let servers = spec(id).servers[0];
    write_file(
      &path,
      &format!(
        "{{\n  // mine\n  \"{servers}\": {{ \"other\": {{ \"type\": \"http\", \"url\": \"https://x.example\" }}, }},\n}}\n"
      ),
    );
    add_in(env, id, &target()).expect("add");
    let parsed: Value = serde_json::from_str(&read(&path)).expect("plain JSON");
    assert_eq!(parsed[servers]["other"]["url"], "https://x.example");
    remove_in(env, id, &target()).expect("remove");
    assert!(serde_json::from_str::<Value>(&read(&path)).is_ok(), "{id}");
  }
}

#[test]
fn opencode_writes_where_the_file_keeps_its_servers() {
  let home = home(Platform::Linux);
  let env = &home.env;
  let path = path_of(env, "opencode");
  write_file(
    &path,
    "{\n  \"mcp\": { \"servers\": { \"other\": { \"type\": \"remote\", \"url\": \"https://x.example\" } } }\n}\n",
  );
  add_in(env, "opencode", &target()).expect("add");
  let parsed: Value = serde_json::from_str(&read(&path)).expect("json");
  let entry = &parsed["mcp"]["servers"][SERVER_NAME];
  assert_eq!(entry["type"], "remote");
  assert!(entry.get("enabled").is_none(), "{entry}");
  assert!(parsed["mcp"].get(SERVER_NAME).is_none(), "no mixed layout");
  assert!(status(env, "opencode", &target()).current);
  remove_in(env, "opencode", &target()).expect("remove");
  assert!(!status(env, "opencode", &target()).connected);

  write_file(
    &path,
    "{\n  \"mcp\": { \"other\": { \"type\": \"local\", \"command\": [\"x\"] } }\n}\n",
  );
  add_in(env, "opencode", &target()).expect("add");
  let parsed: Value = serde_json::from_str(&read(&path)).expect("json");
  assert_eq!(parsed["mcp"][SERVER_NAME]["enabled"], true);
}

#[test]
fn fx_keeps_using_its_old_key_when_the_file_has_only_that() {
  let home = home(Platform::Linux);
  let env = &home.env;
  let path = path_of(env, "fx");
  write_file(
    &path,
    "{\"mcp\": {\"other\": {\"type\": \"stdio\", \"command\": [\"x\"]}}}",
  );
  add_in(env, "fx", &target()).expect("add");
  let parsed: Value = serde_json::from_str(&read(&path)).expect("json");
  assert_eq!(parsed["mcp"][SERVER_NAME]["command"], BRIDGE);
  assert!(
    parsed.get("mcpServers").is_none(),
    "fx must not see both keys"
  );
  remove_in(env, "fx", &target()).expect("remove");
  let parsed: Value = serde_json::from_str(&read(&path)).expect("json");
  assert!(parsed["mcp"].get(SERVER_NAME).is_none());
  assert!(parsed["mcp"].get("other").is_some());
}

#[test]
fn continue_keeps_its_own_file_unless_the_user_shares_it() {
  let home = home(Platform::Linux);
  let env = &home.env;
  install(env, "continue");
  let path = path_of(env, "continue");
  add_in(env, "continue", &target()).expect("add");
  assert!(path.exists());
  remove_in(env, "continue", &target()).expect("remove");
  assert!(!path.exists(), "the file goes with the entry");

  add_in(env, "continue", &target()).expect("add");
  let mut text = read(&path);
  text = text.replacen(
    "\"mcpServers\": {",
    "\"mcpServers\": {\n    \"mine\": { \"command\": \"x\" },",
    1,
  );
  fs::write(&path, text).expect("write");
  remove_in(env, "continue", &target()).expect("remove");
  assert!(read(&path).contains("\"mine\""), "a shared file stays");
}

#[test]
fn listing_reports_each_state() {
  let home = home(Platform::Linux);
  let env = &home.env;
  install(env, "cursor");
  install(env, "vscode");
  add_in(env, "vscode", &with_token("tok_old")).expect("add");
  install(env, "zed");
  add_in(env, "zed", &target()).expect("add");
  let list = list_in(env, &target());
  assert_eq!(list.len(), CLIENTS.len());
  let find = |id: &str| list.iter().find(|c| c.id == id).expect(id).clone();
  let ready = find("cursor");
  assert!(ready.detected && !ready.connected);
  let stale = find("vscode");
  assert!(stale.connected && !stale.current);
  let added = find("zed");
  assert!(added.connected && added.current);
  let absent = find("goose");
  assert!(!absent.detected && !absent.connected);
  assert!(
    added.display_path.starts_with("~/"),
    "{}",
    added.display_path
  );

  let (added, failed) = add_all_in(env, &target());
  assert!(failed.is_empty(), "{failed:?}");
  assert_eq!(added, vec!["cursor".to_string(), "vscode".to_string()]);
}

#[test]
fn the_status_serialises_in_camel_case() {
  let home = home(Platform::Linux);
  let value = serde_json::to_value(status(&home.env, "claude-desktop", &target())).expect("json");
  assert_eq!(value["category"], "desktop-app");
  assert_eq!(value["transport"], "stdio");
  assert!(value.get("configPath").is_some() && value.get("displayPath").is_some());
}

#[test]
fn try_accepts_only_local_api_paths() {
  for good in [
    "/v1/devices",
    "/v1/openapi.json",
    "/v1/devices/Pixel%208/logcat?lines=5",
  ] {
    assert!(examples::check_path(good).is_ok(), "{good}");
  }
  for bad in [
    "/mcp",
    "v1/devices",
    "/v1/../mcp",
    "//evil.example/v1/",
    "/v1/devices#x",
    "/v1/ space",
    "/v1/@host",
  ] {
    assert!(examples::check_path(bad).is_err(), "{bad}");
  }
}

#[test]
fn bodies_are_pretty_and_cut_on_a_character_boundary() {
  let (body, cut) = examples::shape_body("{\"a\":1}");
  assert_eq!(body, "{\n  \"a\": 1\n}");
  assert!(!cut);
  let long = "é".repeat(40_000);
  let (body, cut) = examples::shape_body(&long);
  assert!(cut && body.len() <= 64 * 1024);
}

#[test]
fn the_openapi_file_gets_a_free_name() {
  let dir = tempfile::tempdir().expect("tempdir");
  let first = examples::save_openapi_in(dir.path(), PORT).expect("save");
  let second = examples::save_openapi_in(dir.path(), PORT).expect("save");
  assert_eq!(first, dir.path().join("emufleet-openapi.json"));
  assert_eq!(second, dir.path().join("emufleet-openapi-2.json"));
  let document: Value = serde_json::from_str(&read(&first)).expect("json");
  assert!(document["paths"]["/v1/devices"].is_object());
}
