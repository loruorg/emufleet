//! Agent tools for the saved proxies and VPNs.

use super::app::to_json;
use super::backend::{ApiError, Outcome};
use super::tools::{Effect, NoArgs, ParseError, Tool, args, invalid, object, require_text};
use crate::commands;
use crate::egress::model::{ProxyInput, ProxyProtocol};
use crate::egress::service;
use serde::Deserialize;
use serde_json::{Value, json};
use std::fmt;

pub const NAMES: &[&str] = &[
  "list_routes",
  "add_proxy",
  "import_routes",
  "check_route",
  "delete_route",
];

/// Longest import text accepted, in bytes.
const IMPORT_MAX_BYTES: usize = 512 * 1024;

#[derive(Debug, Clone, PartialEq)]
pub enum RouteOp {
  List,
  Add(AddProxyArgs),
  Import(ImportArgs),
  Check(RouteArgs),
  Delete(RouteArgs),
}

/// A proxy from a link, or from fields. The backend refuses a call with
/// neither.
#[derive(Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AddProxyArgs {
  #[serde(default)]
  pub link: Option<String>,
  #[serde(default)]
  pub protocol: Option<ProxyProtocol>,
  #[serde(default)]
  pub host: Option<String>,
  #[serde(default)]
  pub port: Option<u16>,
  #[serde(default)]
  pub username: Option<String>,
  #[serde(default)]
  pub password: Option<String>,
  #[serde(default)]
  pub cipher: Option<String>,
  #[serde(default)]
  pub name: Option<String>,
  #[serde(default)]
  pub tags: Option<Vec<String>>,
}

impl fmt::Debug for AddProxyArgs {
  /// No password or share link in a log line.
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    f.debug_struct("AddProxyArgs")
      .field("link", &self.link.as_ref().map(|_| "…"))
      .field("protocol", &self.protocol)
      .field("host", &self.host)
      .field("port", &self.port)
      .field("username", &self.username)
      .field("password", &self.password.as_ref().map(|_| "…"))
      .field("name", &self.name)
      .finish()
  }
}

#[derive(Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ImportArgs {
  /// Proxy lines, share links, a JSON export or WireGuard text.
  pub text: String,
  #[serde(default)]
  pub default_protocol: Option<ProxyProtocol>,
}

impl fmt::Debug for ImportArgs {
  /// The text can hold passwords and keys, so only its size is shown.
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    f.debug_struct("ImportArgs")
      .field("text_bytes", &self.text.len())
      .field("default_protocol", &self.default_protocol)
      .finish()
  }
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RouteArgs {
  pub route_id: String,
}

pub fn parse(name: &str, value: Value) -> Result<RouteOp, ParseError> {
  Ok(match name {
    "list_routes" => {
      args::<NoArgs>(name, value)?;
      RouteOp::List
    }
    "add_proxy" => RouteOp::Add(args(name, value)?),
    "import_routes" => {
      let a: ImportArgs = args(name, value)?;
      require_text("text", &a.text)?;
      if a.text.len() > IMPORT_MAX_BYTES {
        return Err(invalid(format!(
          "text is longer than {IMPORT_MAX_BYTES} bytes."
        )));
      }
      RouteOp::Import(a)
    }
    "check_route" | "delete_route" => {
      let a: RouteArgs = args(name, value)?;
      require_text("route_id", &a.route_id)?;
      if name == "check_route" {
        RouteOp::Check(a)
      } else {
        RouteOp::Delete(a)
      }
    }
    other => return Err(ParseError::UnknownTool(other.to_string())),
  })
}

fn route_id() -> Value {
  json!({ "type": "string", "description": "Route id from list_routes." })
}

fn protocol() -> Value {
  json!({
    "type": "string",
    "enum": ["http", "https", "socks4", "socks5", "shadowsocks", "vless", "vmess", "trojan"],
  })
}

pub fn tools() -> Vec<Tool> {
  vec![
    Tool {
      name: "list_routes",
      title: "List routes",
      description: "List the saved proxies and VPNs. Passwords and keys are never returned.",
      effect: Effect::ReadOnly,
      idempotent: true,
      input_schema: object(json!({}), &[]),
    },
    Tool {
      name: "add_proxy",
      title: "Add proxy",
      description: "Save a proxy. Give a link (a proxy line or a share link), or protocol, host and port.",
      effect: Effect::Write,
      idempotent: false,
      input_schema: object(
        json!({
          "link": { "type": "string", "description": "A line such as host:port:user:pass, or a link such as socks5://user:pass@host:1080, ss://..., vless://..., vmess://... or trojan://...." },
          "protocol": protocol(),
          "host": { "type": "string" },
          "port": { "type": "integer", "minimum": 1, "maximum": 65535 },
          "username": { "type": "string" },
          "password": { "type": "string" },
          "cipher": { "type": "string", "description": "Shadowsocks cipher, such as chacha20-ietf-poly1305." },
          "name": { "type": "string", "description": "Display name. Default: the link name, else host:port." },
          "tags": { "type": "array", "items": { "type": "string" } },
        }),
        &[],
      ),
    },
    Tool {
      name: "import_routes",
      title: "Import routes",
      description: "Save every valid route in a text: proxy lines, share links, a JSON export or WireGuard configs. Routes that are already saved are skipped.",
      effect: Effect::Write,
      idempotent: false,
      input_schema: object(
        json!({
          "text": { "type": "string", "description": "One proxy or link per line, a JSON export, or one or more WireGuard .conf texts." },
          "default_protocol": protocol(),
        }),
        &["text"],
      ),
    },
    Tool {
      name: "check_route",
      title: "Check route",
      description: "Send one HTTPS request through a route. Returns the exit address, country and latency.",
      effect: Effect::Write,
      idempotent: false,
      input_schema: object(json!({ "route_id": route_id() }), &["route_id"]),
    },
    Tool {
      name: "delete_route",
      title: "Delete route",
      description: "Delete a saved route. Refused while an app uses it.",
      effect: Effect::Destructive,
      idempotent: true,
      input_schema: object(json!({ "route_id": route_id() }), &["route_id"]),
    },
  ]
}

pub async fn run(op: RouteOp) -> Result<Outcome, ApiError> {
  match op {
    RouteOp::List => to_json(service::library_view()),
    RouteOp::Add(a) => add_proxy(a).await,
    RouteOp::Import(a) => import_routes(a),
    RouteOp::Check(a) => to_json(
      service::check(&a.route_id)
        .await
        .map_err(ApiError::from_command)?,
    ),
    RouteOp::Delete(a) => {
      commands::egress_delete(a.route_id.clone())
        .await
        .map_err(ApiError::from_command)?;
      to_json(json!({ "deleted": true, "route_id": a.route_id }))
    }
  }
}

async fn add_proxy(a: AddProxyArgs) -> Result<Outcome, ApiError> {
  let input = ProxyInput {
    id: None,
    name: a.name,
    tags: a.tags,
    link: a.link,
    protocol: a.protocol,
    host: a.host,
    port: a.port,
    username: a.username.map(Some),
    password: a.password.map(Some),
    cipher: a.cipher,
  };
  to_json(
    service::save_proxy(input)
      .await
      .map_err(ApiError::from_command)?,
  )
}

/// Save every item that parses and is not saved yet, and report the rest.
fn import_routes(a: ImportArgs) -> Result<Outcome, ApiError> {
  let preview = service::preview(&a.text, a.default_protocol);
  let lines: Vec<usize> = preview
    .items
    .iter()
    .filter(|item| item.ok && item.duplicate_of.is_none())
    .map(|item| item.line)
    .collect();
  let errors: Vec<Value> = preview
    .items
    .iter()
    .filter_map(|item| {
      let error = item.error.as_ref()?;
      Some(json!({ "line": item.line, "error": error }))
    })
    .collect();
  let duplicates = preview
    .items
    .iter()
    .filter(|item| item.duplicate_of.is_some())
    .count();
  let result =
    service::commit(&a.text, &lines, a.default_protocol).map_err(ApiError::from_command)?;
  to_json(json!({
    "format": preview.format,
    "added": result.added,
    "ids": result.ids,
    "duplicates": duplicates,
    "errors": errors,
  }))
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn every_name_has_a_tool() {
    let names: Vec<&str> = tools().iter().map(|tool| tool.name).collect();
    assert_eq!(names, NAMES);
  }

  #[test]
  fn route_tools_check_their_arguments() {
    for (name, value) in [
      ("import_routes", json!({ "text": "  " })),
      (
        "import_routes",
        json!({ "text": "x".repeat(IMPORT_MAX_BYTES + 1) }),
      ),
      ("add_proxy", json!({ "protocol": "gopher" })),
      ("delete_route", json!({ "route_id": "" })),
      ("list_routes", json!({ "x": 1 })),
    ] {
      assert!(parse(name, value).is_err(), "{name}");
    }
  }

  #[test]
  fn route_arguments_never_print_a_secret() {
    for (name, value) in [
      (
        "add_proxy",
        json!({ "link": "socks5://bob:hunter2@h:1", "password": "hunter2" }),
      ),
      ("import_routes", json!({ "text": "bob:hunter2@h:1" })),
    ] {
      let op = parse(name, value).expect("parse");
      assert!(!format!("{op:?}").contains("hunter2"), "{op:?}");
    }
  }
}
