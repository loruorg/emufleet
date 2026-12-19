//! What the stdio bridge does on its own while the app is off.
//!
//! It answers `initialize`, `ping` and `tools/list` from the tool table built
//! into it, so an AI client keeps the server instead of marking it failed,
//! and answers each tool call with a tool error that says what to do. When
//! the user allows it, a tool call starts the app first.

use super::mcp;
use super::tools::{self, TOOLS};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

pub const APP_OFF: &str = "EmuFleet is not running, or its local API is off. Open EmuFleet, \
turn on the local API in Connect, and call the tool again.";

/// How long a started app may take to answer on its port.
const START_WAIT: Duration = Duration::from_secs(40);
const START_POLL: Duration = Duration::from_millis(500);

/// The local answer to one request, or `None` for a notification.
fn answer(message: &Value) -> Option<Value> {
  let id = message.get("id")?.clone();
  let method = message.get("method")?.as_str()?;
  let params = message.get("params").cloned().unwrap_or(Value::Null);
  let result = match method {
    "initialize" => mcp::initialize_result(&params),
    "ping" => json!({}),
    "tools/list" => json!({ "tools": TOOLS.iter().map(tools::Tool::to_json).collect::<Vec<_>>() }),
    "tools/call" => mcp::tool_error(APP_OFF),
    other => {
      return Some(json!({
        "jsonrpc": "2.0",
        "id": id,
        "error": { "code": -32601, "message": format!("Method not found: {other}") },
      }));
    }
  };
  Some(json!({ "jsonrpc": "2.0", "id": id, "result": result }))
}

/// The local answers to `message`, one line, and the protocol version an
/// `initialize` in it agreed.
pub fn reply(message: &Value) -> (Option<String>, Option<&'static str>) {
  let agreed = |m: &Value| {
    (m.get("method").and_then(Value::as_str) == Some("initialize"))
      .then(|| mcp::negotiate(m["params"]["protocolVersion"].as_str()))
  };
  match message {
    Value::Array(batch) => {
      let replies: Vec<Value> = batch.iter().filter_map(answer).collect();
      let line = (!replies.is_empty()).then(|| Value::Array(replies).to_string());
      (line, batch.iter().find_map(agreed))
    }
    single => (answer(single).map(|v| v.to_string()), agreed(single)),
  }
}

/// True when `message` calls a tool, which is worth starting the app for.
pub fn calls_a_tool(message: &Value) -> bool {
  let is_call = |m: &Value| m.get("method").and_then(Value::as_str) == Some("tools/call");
  match message {
    Value::Array(batch) => batch.iter().any(is_call),
    single => is_call(single),
  }
}

/// The app beside the running binary: the bridge is `emufleet-mcp` in the
/// same folder, or the app itself with `--mcp-stdio`.
fn app_beside(exe: &Path) -> Option<PathBuf> {
  let is_app = |path: &Path| {
    path
      .file_stem()
      .and_then(|stem| stem.to_str())
      .is_some_and(|stem| stem.eq_ignore_ascii_case("emufleet"))
  };
  if is_app(exe) {
    return Some(exe.to_path_buf());
  }
  std::fs::read_dir(exe.parent()?)
    .ok()?
    .filter_map(|entry| entry.ok().map(|entry| entry.path()))
    .find(|path| path.is_file() && is_app(path))
}

/// The macOS bundle that holds `exe`, if any.
fn bundle_of(exe: &Path) -> Option<&Path> {
  exe
    .ancestors()
    .find(|dir| dir.extension().is_some_and(|ext| ext == "app"))
}

/// Start the app without bringing a window to the front.
fn launch() -> bool {
  let Ok(exe) = std::env::current_exe() else {
    return false;
  };
  let mut command = match (cfg!(target_os = "macos"), bundle_of(&exe)) {
    (true, Some(bundle)) => {
      let mut open = Command::new("open");
      open.arg("-g").arg(bundle);
      open
    }
    _ => match app_beside(&exe) {
      Some(app) => Command::new(app),
      None => return false,
    },
  };
  command
    .stdin(Stdio::null())
    .stdout(Stdio::null())
    .stderr(Stdio::null())
    .spawn()
    .is_ok()
}

/// Start the app and wait until its API answers at `health_url`. One start
/// at a time in this bridge; a second caller waits for the first.
pub async fn start_app(client: &reqwest::Client, health_url: &str) -> bool {
  static STARTING: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
  let _one = STARTING.lock().await;
  let up = || async {
    client
      .get(health_url)
      .send()
      .await
      .is_ok_and(|r| r.status().is_success())
  };
  if up().await {
    return true;
  }
  if !launch() {
    return false;
  }
  let deadline = Instant::now() + START_WAIT;
  while Instant::now() < deadline {
    tokio::time::sleep(START_POLL).await;
    if up().await {
      return true;
    }
  }
  false
}

#[cfg(test)]
mod tests {
  use super::*;

  fn line(reply: Option<String>) -> Value {
    serde_json::from_str(&reply.expect("a reply")).expect("json")
  }

  #[test]
  fn initialize_and_the_tool_list_are_answered_while_the_app_is_off() {
    let (init, agreed) = reply(&json!({
      "jsonrpc": "2.0", "id": 1, "method": "initialize",
      "params": { "protocolVersion": "2024-11-05" },
    }));
    let init = line(init);
    assert_eq!(init["result"]["protocolVersion"], "2024-11-05");
    assert_eq!(agreed, Some("2024-11-05"));

    let (list, _) = reply(&json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list" }));
    assert_eq!(
      line(list)["result"]["tools"]
        .as_array()
        .expect("tools")
        .len(),
      TOOLS.len()
    );

    let call = json!({ "jsonrpc": "2.0", "id": 3, "method": "tools/call", "params": { "name": "list_devices" } });
    assert!(calls_a_tool(&call));
    let (result, _) = reply(&call);
    let result = line(result);
    assert_eq!(result["result"]["isError"], true);
    assert_eq!(result["result"]["content"][0]["text"], APP_OFF);
  }

  #[test]
  fn notifications_get_nothing_and_batches_get_one_line() {
    let note = json!({ "jsonrpc": "2.0", "method": "notifications/initialized" });
    assert_eq!(reply(&note).0, None);
    assert!(!calls_a_tool(&note));
    let batch = json!([note, { "jsonrpc": "2.0", "id": 9, "method": "ping" }]);
    let replies = line(reply(&batch).0);
    assert_eq!(replies.as_array().expect("array").len(), 1);
    assert_eq!(replies[0]["id"], 9);
  }

  #[test]
  fn the_app_is_found_beside_the_bridge_or_in_its_bundle() {
    let dir = tempfile::tempdir().expect("tempdir");
    let bridge = dir.path().join("emufleet-mcp");
    let app = dir.path().join("EmuFleet");
    std::fs::write(&bridge, b"").expect("bridge");
    std::fs::write(&app, b"").expect("app");
    assert_eq!(app_beside(&bridge), Some(app.clone()));
    assert_eq!(app_beside(&app), Some(app));
    let inside = Path::new("/Applications/EmuFleet.app/Contents/MacOS/emufleet-mcp");
    assert_eq!(
      bundle_of(inside),
      Some(Path::new("/Applications/EmuFleet.app"))
    );
    assert_eq!(bundle_of(Path::new("/usr/local/bin/emufleet-mcp")), None);
  }
}
