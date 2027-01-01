//! What the stdio bridge does on its own while the app is off.
//!
//! It answers `initialize`, `ping` and `tools/list` from the tool table built
//! into it, so an AI client keeps the server instead of marking it failed,
//! and answers each tool call with a tool error that says what to do. When
//! the user allows it, a tool call starts the app first.

use super::{mcp, stateless};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

pub const APP_OFF: &str = "EmuFleet is not running, or its local API is off. Open EmuFleet, \
turn on the local API in Connect (or run `emufleet api on`), and call the tool again.";

/// How long a started app may take to answer on its port.
const START_WAIT: Duration = Duration::from_secs(40);
const START_POLL: Duration = Duration::from_millis(500);

/// The local answer to one request, or `None` for a notification.
fn answer(message: &Value) -> Option<Value> {
  let id = message.get("id")?.clone();
  let method = message.get("method")?.as_str()?;
  let params = message.get("params").cloned().unwrap_or(Value::Null);
  let modern = match stateless::check(message, None) {
    Ok(modern) => modern,
    Err(refusal) => return Some(refusal.to_json(&id)),
  };
  let result = match method {
    "server/discover" => mcp::discovery(),
    "initialize" => mcp::initialize_result(&params),
    "ping" => json!({}),
    "tools/list" if modern => stateless::cacheable(mcp::tool_list()),
    "tools/list" => mcp::tool_list(),
    "tools/call" => mcp::tool_error(APP_OFF),
    other => {
      return Some(json!({
        "jsonrpc": "2.0",
        "id": id,
        "error": { "code": -32601, "message": format!("Method not found: {other}") },
      }));
    }
  };
  let result = if modern {
    stateless::complete(result)
  } else {
    result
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
  // Whole names: a build leaves `emufleet.pdb` and `emufleet.d` there too.
  let name = format!("emufleet{}", std::env::consts::EXE_SUFFIX);
  let is_app = |path: &Path| {
    path
      .file_name()
      .and_then(|file| file.to_str())
      .is_some_and(|file| file.eq_ignore_ascii_case(&name))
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

/// This executable, with links resolved: Homebrew links the bridge into its
/// own `bin` folder, where no app is.
pub fn own_executable() -> Option<PathBuf> {
  let exe = std::env::current_exe().ok()?;
  Some(std::fs::canonicalize(&exe).unwrap_or(exe))
}

/// Start the app the way the desktop does. A child of this process would get
/// every pipe that this process got, also with its own streams set to null,
/// and a caller that reads the output would wait until the app quits.
#[cfg(windows)]
fn start_apart(app: &Path, arguments: &[String]) -> Result<(), String> {
  let line: Vec<String> = arguments.iter().map(|text| quoted(text)).collect();
  let app = app.to_string_lossy();
  // The desktop does not take the long form of a path.
  let app = app.strip_prefix(r"\\?\").unwrap_or(&app);
  open::with_detached(line.join(" "), app).map_err(|e| format!("EmuFleet did not start: {e}"))
}

/// One argument as a Windows program reads it from its command line: in
/// quotes, with a backslash before each quote, and each backslash that stands
/// before a quote doubled. Pure.
#[cfg(any(windows, test))]
fn quoted(text: &str) -> String {
  let mut line = String::from('"');
  let mut slashes = 0;
  for letter in text.chars() {
    if letter == '"' {
      line.push_str(&"\\".repeat(slashes + 1));
    }
    slashes = if letter == '\\' { slashes + 1 } else { 0 };
    line.push(letter);
  }
  line.push_str(&"\\".repeat(slashes));
  line.push('"');
  line
}

/// Start the app without bringing a window to the front, and pass it
/// `arguments`. An app that runs already gets the arguments and stays.
pub fn launch(arguments: &[String]) -> Result<(), String> {
  let exe = own_executable().ok_or("The path of this program could not be read.")?;
  let mut command = match (cfg!(target_os = "macos"), bundle_of(&exe)) {
    (true, Some(bundle)) => {
      let mut open = Command::new("open");
      open.arg("-g");
      if !arguments.is_empty() {
        // Without `-n`, `open` drops the arguments when the app runs.
        open.arg("-n");
      }
      open.arg(bundle);
      if !arguments.is_empty() {
        open.arg("--args").args(arguments);
      }
      open
    }
    _ => {
      let app = app_beside(&exe).ok_or_else(|| {
        format!(
          "The EmuFleet app is not beside {}. Install it from https://emufleet.com/download",
          exe.display()
        )
      })?;
      #[cfg(windows)]
      return start_apart(&app, arguments);
      #[cfg(not(windows))]
      {
        let mut app = Command::new(app);
        app.args(arguments);
        app
      }
    }
  };
  // The app outlives the shell or the agent that ran the command.
  #[cfg(unix)]
  std::os::unix::process::CommandExt::process_group(&mut command, 0);
  command
    .stdin(Stdio::null())
    .stdout(Stdio::null())
    .stderr(Stdio::null())
    .spawn()
    .map(|_| ())
    .map_err(|e| format!("EmuFleet did not start: {e}"))
}

/// Start the app and wait until its API answers at `health_url`. One start
/// at a time in this bridge; a second caller waits for the first.
pub async fn start_app(client: &reqwest::Client, health_url: &str) -> bool {
  start_app_with(client, health_url, &[]).await
}

/// [`start_app`], with arguments for the app.
pub async fn start_app_with(
  client: &reqwest::Client,
  health_url: &str,
  arguments: &[String],
) -> bool {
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
  if let Err(error) = launch(arguments) {
    eprintln!("emufleet: {error}");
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
  use crate::api::tools::TOOLS;

  #[test]
  fn a_windows_argument_keeps_its_spaces_quotes_and_slashes() {
    assert_eq!(quoted("--api-on"), r#""--api-on""#);
    assert_eq!(quoted("My Notes"), r#""My Notes""#);
    assert_eq!(quoted(r"C:\Users\a\"), r#""C:\Users\a\\""#);
    assert_eq!(quoted(r#"5" phone"#), r#""5\" phone""#);
    assert_eq!(quoted(r#"a\"b"#), r#""a\\\"b""#);
    assert_eq!(quoted(""), r#""""#);
  }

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

    let call = json!({ "jsonrpc": "2.0", "id": 3, "method": "tools/call", "params": { "name": "list_computer_apps" } });
    assert!(calls_a_tool(&call));
    let (result, _) = reply(&call);
    let result = line(result);
    assert_eq!(result["result"]["isError"], true);
    assert_eq!(result["result"]["content"][0]["text"], APP_OFF);
  }

  #[test]
  fn a_client_without_a_handshake_is_answered_while_the_app_is_off() {
    let ask = |method: &str| {
      line(
        reply(&json!({
          "jsonrpc": "2.0", "id": 1, "method": method,
          "params": { "name": "list_computer_apps", "_meta": {
            "io.modelcontextprotocol/protocolVersion": stateless::VERSION,
            "io.modelcontextprotocol/clientCapabilities": {},
          } },
        }))
        .0,
      )
    };
    let found = ask("server/discover");
    assert_eq!(found["result"]["supportedVersions"][0], stateless::VERSION);
    assert_eq!(ask("tools/list")["result"]["cacheScope"], "public");
    let call = ask("tools/call");
    assert_eq!(call["result"]["isError"], true);
    assert_eq!(call["result"]["resultType"], "complete");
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
    let suffix = std::env::consts::EXE_SUFFIX;
    let bridge = dir.path().join(format!("emufleet-mcp{suffix}"));
    let app = dir.path().join(format!("EmuFleet{suffix}"));
    std::fs::write(&bridge, b"").expect("bridge");
    for other in ["emufleet.d", "emufleet.pdb", "emufleet.txt"] {
      std::fs::write(dir.path().join(other), b"").expect("not the app");
    }
    assert_eq!(app_beside(&bridge), None);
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
