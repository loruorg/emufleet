//! The EmuFleet server entry: its shape in each client, and how to recognise
//! an entry that is EmuFleet's, under any name.

use super::clients::{ClientSpec, Transport};
use super::document::Entry;
use serde_json::{Value, json};
use std::path::Path;

/// The name EmuFleet's entry gets in every client.
pub const SERVER_NAME: &str = "emufleet";

/// What gets written into a client: the local server and the bridge.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Target {
  pub port: u16,
  /// `None` until the API has made one.
  pub token: Option<String>,
  /// The stdio bridge: `emufleet-mcp`, or the app with `--mcp-stdio`.
  pub command: String,
  pub args: Vec<String>,
  /// Every client starts the bridge, so no file holds the token.
  pub bridge_only: bool,
  /// Why `command` is no place for a client to start the bridge from, such
  /// as a disk image that goes away.
  pub bridge_problem: Option<String>,
}

impl Target {
  pub fn url(&self) -> String {
    format!("http://127.0.0.1:{}/mcp", self.port)
  }

  /// Whether `spec` gets the stdio bridge rather than the URL and token.
  pub fn stdio_for(&self, spec: &ClientSpec) -> bool {
    self.bridge_only || spec.transport == Transport::Stdio
  }
}

/// The entry `spec` gets for `target`. An HTTP entry needs the token; a
/// bridge entry needs a bridge in a lasting place.
pub fn entry_for(spec: &ClientSpec, target: &Target) -> Result<Entry, String> {
  if target.stdio_for(spec) {
    if let Some(problem) = &target.bridge_problem {
      return Err(problem.clone());
    }
    return Ok(stdio_entry(spec.id, &target.command, &target.args));
  }
  let token = target
    .token
    .as_deref()
    .ok_or("The local API has no token yet.")?;
  Ok(http_entry(spec.id, &target.url(), token))
}

/// Whether the entry for `spec` carries the token.
pub fn holds_token(spec: &ClientSpec, target: &Target) -> bool {
  !target.stdio_for(spec)
}

fn http_entry(id: &str, url: &str, token: &str) -> Entry {
  let url = json!(url);
  let headers = json!({ "Authorization": format!("Bearer {token}") });
  let mut entry: Entry = match id {
    "antigravity" | "windsurf" => vec![("serverUrl", url)],
    // Codex takes no `type`: a `url` makes the server streamable HTTP.
    "amp" | "codex" | "cursor" | "grok-build" | "junie" | "kiro" | "lm-studio" | "mastracode"
    | "pi" | "warp" => vec![("url", url)],
    // `url` is SSE here; streamable HTTP is `httpUrl`.
    "qwen-code" => vec![("httpUrl", url)],
    "cline" | "cline-cli" => vec![
      ("url", url),
      ("type", json!("streamableHttp")),
      ("disabled", json!(false)),
    ],
    "kimi-code" => vec![("transport", json!("http")), ("url", url)],
    "github-copilot-cli" => vec![
      ("type", json!("http")),
      ("url", url),
      ("tools", json!(["*"])),
    ],
    "zed" => vec![
      ("source", json!("custom")),
      ("type", json!("http")),
      ("url", url),
    ],
    "opencode" | "kilo-code" => vec![
      ("type", json!("remote")),
      ("url", url),
      ("enabled", json!(true)),
    ],
    "goose" => vec![
      ("name", json!(SERVER_NAME)),
      (
        "description",
        json!("Android apps that run on this computer, in EmuFleet"),
      ),
      ("type", json!("streamable_http")),
      ("uri", url),
    ],
    // Augment, Claude Code, Continue, Crush, Factory, Gemini CLI, MCPorter
    // and VS Code: the standard streamable HTTP shape.
    _ => vec![("type", json!("http")), ("url", url)],
  };
  entry.push(match id {
    "codex" => ("http_headers", headers),
    _ => ("headers", headers),
  });
  match id {
    "factory" => entry.push(("disabled", json!(false))),
    "goose" => {
      entry.push(("enabled", json!(true)));
      entry.push(("timeout", json!(300)));
    }
    _ => {}
  }
  entry
}

/// The bridge entry, in each client's own shape.
fn stdio_entry(id: &str, command: &str, args: &[String]) -> Entry {
  let mut entry: Entry = match id {
    // A local server is one command array.
    "opencode" | "kilo-code" => {
      let mut line = vec![command.to_string()];
      line.extend(args.iter().cloned());
      return vec![
        ("type", json!("local")),
        ("command", json!(line)),
        ("enabled", json!(true)),
      ];
    }
    "goose" => {
      return vec![
        ("name", json!(SERVER_NAME)),
        (
          "description",
          json!("Android apps that run on this computer, in EmuFleet"),
        ),
        ("type", json!("stdio")),
        ("cmd", json!(command)),
        ("args", json!(args)),
        ("enabled", json!(true)),
        ("timeout", json!(300)),
      ];
    }
    "zed" => vec![("source", json!("custom")), ("command", json!(command))],
    "github-copilot-cli" => vec![("type", json!("local")), ("command", json!(command))],
    "claude-code" | "crush" | "factory" | "fx" | "vscode" => {
      vec![("type", json!("stdio")), ("command", json!(command))]
    }
    _ => vec![("command", json!(command))],
  };
  if !args.is_empty() || id == "zed" {
    entry.push(("args", json!(args)));
  }
  match id {
    "github-copilot-cli" => entry.push(("tools", json!(["*"]))),
    "cline" | "cline-cli" | "factory" => entry.push(("disabled", json!(false))),
    _ => {}
  }
  entry
}

/// Keys that say how a client reaches a server. An update of an entry the
/// user may have edited changes these and keeps every other key.
const TRANSPORT_KEYS: &[&str] = &[
  "url",
  "uri",
  "serverUrl",
  "httpUrl",
  "headers",
  "http_headers",
  "command",
  "cmd",
  "args",
  "type",
  "transport",
];

/// The key changes that make the existing entry `old` reach EmuFleet as
/// `entry` does: each transport key set or removed, the `Authorization`
/// header replaced in a header map that keeps its other headers, and a key
/// of `entry` the user does not have added. `None` removes a key.
pub fn patch(old: &Value, entry: &Entry) -> Vec<(String, Option<Value>)> {
  let get = |key: &str| entry.iter().find(|(k, _)| *k == key).map(|(_, v)| v);
  let mut changes = Vec::new();
  for key in TRANSPORT_KEYS {
    let wanted = get(key).map(|value| match (HEADER_KEYS.contains(key), old.get(*key)) {
      (true, Some(Value::Object(kept))) => merged_headers(kept, value),
      _ => value.clone(),
    });
    match (old.get(*key), wanted) {
      (Some(have), Some(want)) if *have == want => {}
      (None, None) => {}
      (_, want) => changes.push(((*key).to_string(), want)),
    }
  }
  for (key, value) in entry {
    if !TRANSPORT_KEYS.contains(key) && old.get(*key).is_none() {
      changes.push(((*key).to_string(), Some(value.clone())));
    }
  }
  changes
}

/// `kept` with its `Authorization` header from `ours`.
fn merged_headers(kept: &serde_json::Map<String, Value>, ours: &Value) -> Value {
  let mut headers: serde_json::Map<String, Value> = kept
    .iter()
    .filter(|(name, _)| !name.eq_ignore_ascii_case("authorization"))
    .map(|(name, value)| (name.clone(), value.clone()))
    .collect();
  if let Some(ours) = ours.as_object() {
    headers.extend(
      ours
        .iter()
        .map(|(name, value)| (name.clone(), value.clone())),
    );
  }
  Value::Object(headers)
}

/// Entry fields that hold a server URL, across the clients.
const URL_KEYS: &[&str] = &["url", "uri", "serverUrl", "httpUrl"];
/// Entry fields that hold request headers.
const HEADER_KEYS: &[&str] = &["headers", "http_headers"];

/// The port of a loopback `/mcp` URL, as EmuFleet serves it.
fn local_mcp_port(url: &str) -> Option<u16> {
  let url = url::Url::parse(url.trim()).ok()?;
  if url.scheme() != "http" || url.path().trim_end_matches('/') != "/mcp" {
    return None;
  }
  match url.host()? {
    url::Host::Ipv4(ip) if ip.is_loopback() => {}
    url::Host::Ipv6(ip) if ip.is_loopback() => {}
    url::Host::Domain(name) if name.eq_ignore_ascii_case("localhost") => {}
    _ => return None,
  }
  url.port_or_known_default()
}

fn url_of(value: &Value) -> Option<&str> {
  URL_KEYS
    .iter()
    .find_map(|key| value.get(key).and_then(Value::as_str))
}

/// The bearer token an entry sends, from its `Authorization` header.
fn bearer_of(value: &Value) -> Option<&str> {
  HEADER_KEYS.iter().find_map(|field| {
    let (_, header) = value
      .get(field)?
      .as_object()?
      .iter()
      .find(|(name, _)| name.eq_ignore_ascii_case("authorization"))?;
    let (scheme, token) = header.as_str()?.trim().split_once(' ')?;
    scheme.eq_ignore_ascii_case("bearer").then(|| token.trim())
  })
}

fn strings(value: Option<&Value>) -> Vec<String> {
  value
    .and_then(Value::as_array)
    .map(|items| {
      items
        .iter()
        .filter_map(|item| item.as_str().map(str::to_string))
        .collect()
    })
    .unwrap_or_default()
}

/// The command an entry starts, with its arguments. Clients spell it as a
/// string with `args`, as one array, as Goose's `cmd`, or as an object with
/// a `path`.
fn command_of(value: &Value) -> Option<(String, Vec<String>)> {
  let args = || strings(value.get("args"));
  match value.get("command").or_else(|| value.get("cmd"))? {
    Value::String(command) => Some((command.clone(), args())),
    Value::Array(parts) => {
      let mut parts = strings(Some(&Value::Array(parts.clone()))).into_iter();
      Some((parts.next()?, parts.collect()))
    }
    Value::Object(object) => {
      let path = object.get("path")?.as_str()?.to_string();
      Some((path, strings(object.get("args"))))
    }
    _ => None,
  }
}

/// Whether `command` with `args` is EmuFleet's stdio bridge: the exact command
/// written now, or any `emufleet-mcp`, or an `emufleet` app run with
/// `--mcp-stdio`.
fn is_bridge(command: &str, args: &[String], target: &Target) -> bool {
  if command == target.command && args == target.args.as_slice() {
    return true;
  }
  let stem = Path::new(command)
    .file_stem()
    .and_then(|stem| stem.to_str())
    .unwrap_or_default()
    .to_ascii_lowercase();
  stem == "emufleet-mcp" || (stem == "emufleet" && args.iter().any(|arg| arg == "--mcp-stdio"))
}

/// Whether an entry reaches EmuFleet: a loopback `/mcp` URL on the current
/// port or with the current token, or the stdio bridge. A local server of
/// another app on another port is not EmuFleet's.
pub fn points_at_us(value: &Value, target: &Target) -> bool {
  if let Some(port) = url_of(value).and_then(local_mcp_port) {
    return port == target.port
      || target
        .token
        .as_deref()
        .is_some_and(|token| bearer_of(value) == Some(token));
  }
  command_of(value).is_some_and(|(command, args)| is_bridge(&command, &args, target))
}

/// EmuFleet's by name, or EmuFleet's by what it points at.
pub fn is_ours(name: &str, value: &Value, target: &Target) -> bool {
  name == SERVER_NAME || points_at_us(value, target)
}

/// Whether an entry works now: the command is the current bridge, or the
/// URL has the current port and the header the current token. With `stdio`
/// (the bridge for all clients, or a client that has only stdio) a URL entry
/// is not current. A bridge entry the user chose for an HTTP client stays.
pub fn is_current(value: &Value, target: &Target, stdio: bool) -> bool {
  if let Some(url) = url_of(value) {
    return !stdio
      && local_mcp_port(url) == Some(target.port)
      && target.token.is_some()
      && bearer_of(value) == target.token.as_deref();
  }
  command_of(value).is_some_and(|(command, args)| command == target.command && args == target.args)
}
