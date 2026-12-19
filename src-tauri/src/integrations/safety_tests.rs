//! What a write must never do to a user's file: lose their keys, their
//! comments or the file as it was; put the token where they asked for none;
//! or point a client at a bridge that goes away.

use super::entry::Target;
use super::env::Platform;
use super::tests::{
  BRIDGE, TOKEN, entry_of, home, install, path_of, read, status, target, url, with_token,
  write_file,
};
use super::write::backup_path;
use super::*;
use serde_json::json;

#[test]
fn an_update_keeps_the_users_keys_and_headers() {
  let home = home(Platform::MacOs);
  let env = &home.env;
  install(env, "cursor");
  write_file(
    &path_of(env, "cursor"),
    r#"{
  // my servers
  "mcpServers": {
    "emufleet": {
      "url": "http://127.0.0.1:1111/mcp",
      "headers": { "Authorization": "Bearer old", "X-Team": "qa" },
      "env": { "A": "1" },
      "timeout": 5
    }
  }
}
"#,
  );
  update_in(env, "cursor", &target()).expect("update");
  assert_eq!(
    entry_of(env, "cursor"),
    json!({
      "url": url(),
      "headers": { "Authorization": format!("Bearer {TOKEN}"), "X-Team": "qa" },
      "env": { "A": "1" },
      "timeout": 5,
    })
  );
  assert!(read(&path_of(env, "cursor")).contains("// my servers"));
}

#[test]
fn each_write_keeps_the_file_as_it_was_beside_it() {
  let home = home(Platform::Linux);
  let env = &home.env;
  install(env, "cursor");
  let path = path_of(env, "cursor");
  let original = "{ \"mcpServers\": { \"other\": { \"url\": \"http://example.com\" } } }\n";
  write_file(&path, original);
  add_in(env, "cursor", &target()).expect("add");
  assert_eq!(read(&backup_path(&path)), original);
  let first = read(&path);
  update_in(env, "cursor", &with_token("tok_next")).expect("update");
  assert_eq!(
    read(&backup_path(&path)),
    first,
    "one backup: the last state"
  );
  #[cfg(unix)]
  {
    use std::os::unix::fs::PermissionsExt;
    let mode = std::fs::metadata(backup_path(&path))
      .expect("backup")
      .permissions()
      .mode();
    assert_eq!(
      mode & 0o077,
      0,
      "the backup holds a token, so it is owner-only"
    );
  }
}

#[test]
fn goose_keeps_its_comments_through_add_update_and_remove() {
  let home = home(Platform::Linux);
  let env = &home.env;
  install(env, "goose");
  let path = path_of(env, "goose");
  write_file(
    &path,
    "# Goose settings\nGOOSE_PROVIDER: anthropic # cloud\nextensions:\n  # built in\n  developer:\n    enabled: true # keep me\n    type: builtin\n",
  );
  add_in(env, "goose", &target()).expect("add");
  update_in(env, "goose", &with_token("tok_next")).expect("update");
  let text = read(&path);
  for kept in [
    "# Goose settings",
    "GOOSE_PROVIDER: anthropic # cloud",
    "# built in",
    "enabled: true # keep me",
  ] {
    assert!(text.contains(kept), "{kept:?} is gone:\n{text}");
  }
  assert!(status(env, "goose", &with_token("tok_next")).current);
  remove_in(env, "goose", &with_token("tok_next")).expect("remove");
  let text = read(&path);
  assert!(!text.contains("emufleet"), "{text}");
  assert!(text.contains("enabled: true # keep me"), "{text}");
}

fn bridge_only() -> Target {
  Target {
    bridge_only: true,
    ..target()
  }
}

#[test]
fn with_the_bridge_for_all_no_file_holds_the_token() {
  let home = home(Platform::MacOs);
  let env = &home.env;
  for id in ["cursor", "goose", "opencode", "zed", "codex"] {
    install(env, id);
    add_in(env, id, &bridge_only()).unwrap_or_else(|e| panic!("{id}: {e}"));
    let text = read(&path_of(env, id));
    assert!(!text.contains(TOKEN), "{id}: {text}");
    assert!(text.contains(BRIDGE), "{id}: {text}");
    assert!(status(env, id, &bridge_only()).current, "{id}");
    assert!(
      status(env, id, &target()).current,
      "{id}: turning the option off adds no token by itself"
    );
  }
  assert_eq!(
    entry_of(env, "opencode"),
    json!({ "type": "local", "command": [BRIDGE], "enabled": true })
  );
  let (updated, _) = refresh_in(env, &target());
  assert!(updated.is_empty(), "{updated:?}");
  // An update asks for the HTTP shape: the bridge keys go, the URL comes.
  update_in(env, "cursor", &target()).expect("update");
  assert_eq!(
    entry_of(env, "cursor"),
    json!({ "url": url(), "headers": { "Authorization": format!("Bearer {TOKEN}") } })
  );
  // With the option on, a URL entry is stale and the refresh replaces it.
  let (updated, failed) = refresh_in(env, &bridge_only());
  assert!(failed.is_empty(), "{failed:?}");
  assert_eq!(updated, vec!["cursor".to_string()]);
  assert!(!read(&path_of(env, "cursor")).contains(TOKEN));
}

#[test]
fn remove_from_all_clears_every_client() {
  let home = home(Platform::Linux);
  let env = &home.env;
  for id in ["cursor", "claude-code", "goose"] {
    install(env, id);
    add_in(env, id, &target()).expect("add");
  }
  let (removed, failed) = remove_all_in(env, &target());
  assert!(failed.is_empty(), "{failed:?}");
  assert_eq!(removed.len(), 3, "{removed:?}");
  for id in ["cursor", "claude-code", "goose"] {
    assert!(!status(env, id, &target()).connected, "{id}");
  }
}

#[test]
fn a_bridge_in_a_temporary_place_is_never_written() {
  let home = home(Platform::MacOs);
  let env = &home.env;
  install(env, "claude-desktop");
  add_in(env, "claude-desktop", &target()).expect("add");
  let translocated = Target {
    command: "/private/var/folders/x/AppTranslocation/1/d/EmuFleet.app/Contents/MacOS/emufleet-mcp"
      .to_string(),
    bridge_problem: bridge_problem(std::path::Path::new(
      "/private/var/folders/x/AppTranslocation/1/d/EmuFleet.app/Contents/MacOS/emufleet-mcp",
    )),
    ..target()
  };
  assert!(translocated.bridge_problem.is_some());
  let (updated, failed) = refresh_in(env, &translocated);
  assert!(updated.is_empty() && failed.is_empty());
  assert_eq!(
    entry_of(env, "claude-desktop"),
    json!({ "command": BRIDGE })
  );
  assert!(add_in(env, "claude-desktop", &translocated).is_err());
  assert!(bridge_problem(&std::env::temp_dir().join("emufleet-mcp")).is_some());
  assert!(
    bridge_problem(std::path::Path::new(
      "/Applications/EmuFleet.app/Contents/MacOS/emufleet-mcp"
    ))
    .is_none()
  );
}

#[test]
fn a_preview_shows_the_lines_and_hides_the_token() {
  let home = home(Platform::Linux);
  let env = &home.env;
  install(env, "cursor");
  let previews = preview_in(env, Action::Add, Some("cursor"), &target()).expect("preview");
  let [preview] = previews.as_slice() else {
    panic!("{previews:?}");
  };
  assert!(preview.creates_file);
  let added = preview.added.join("\n");
  assert!(added.contains("emufleet"), "{added}");
  assert!(!added.contains(TOKEN), "{added}");
  assert!(!path_of(env, "cursor").exists(), "a preview writes nothing");
  let all = preview_in(env, Action::AddAll, None, &target()).expect("all");
  assert_eq!(all.len(), 1, "only the installed client");
}
