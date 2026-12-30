//! MCP from revision 2026-07-28 on: no handshake and no session. Each request
//! says its version and the client's capabilities in `params._meta`, and over
//! HTTP the headers repeat the version, the method and the tool name.
//!
//! The same endpoint serves the older revisions, which open with
//! `initialize`. A request is served by the rules of the revision it speaks.

use super::mcp::{INVALID_PARAMS, PROTOCOL_HEADER, SUPPORTED_PROTOCOL_VERSIONS, server_info};
use axum::http::HeaderMap;
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use serde_json::{Value, json};

pub const VERSION: &str = "2026-07-28";

pub const METHOD_HEADER: &str = "mcp-method";
pub const NAME_HEADER: &str = "mcp-name";

const VERSION_KEY: &str = "io.modelcontextprotocol/protocolVersion";
const CAPABILITIES_KEY: &str = "io.modelcontextprotocol/clientCapabilities";
const SERVER_KEY: &str = "io.modelcontextprotocol/serverInfo";

const HEADER_MISMATCH: i64 = -32020;
const UNSUPPORTED_VERSION: i64 = -32022;

/// How long a client may keep the tool list. It changes only with an update
/// of the app.
const LIST_TTL_MS: u64 = 3_600_000;

/// A JSON-RPC error for a request that breaks the rules of the revision.
#[derive(Debug, Clone, PartialEq)]
pub struct Refusal {
  pub code: i64,
  pub message: String,
  pub data: Option<Value>,
}

impl Refusal {
  fn new(code: i64, message: impl Into<String>) -> Self {
    Self {
      code,
      message: message.into(),
      data: None,
    }
  }

  pub fn to_json(&self, id: &Value) -> Value {
    let mut error = json!({ "code": self.code, "message": self.message });
    if let Some(data) = &self.data {
      error["data"] = data.clone();
    }
    json!({ "jsonrpc": "2.0", "id": id, "error": error })
  }
}

fn versions() -> Vec<&'static str> {
  std::iter::once(VERSION)
    .chain(SUPPORTED_PROTOCOL_VERSIONS.iter().copied())
    .collect()
}

fn unsupported(requested: &str) -> Refusal {
  Refusal {
    data: Some(json!({ "supported": versions(), "requested": requested })),
    ..Refusal::new(UNSUPPORTED_VERSION, "Unsupported protocol version")
  }
}

/// The version a request names in its `_meta`.
fn named(message: &Value) -> Option<&str> {
  message["params"]["_meta"][VERSION_KEY].as_str()
}

/// A header, decoded when it has the form `=?base64?...?=`.
fn header(headers: &HeaderMap, name: &str) -> Option<String> {
  let value = headers.get(name)?.to_str().ok()?;
  let Some(encoded) = value
    .strip_prefix("=?base64?")
    .and_then(|rest| rest.strip_suffix("?="))
  else {
    return Some(value.to_string());
  };
  String::from_utf8(STANDARD.decode(encoded).ok()?).ok()
}

/// The headers that repeat a request of this revision, for a client of it.
fn repeated(message: &Value) -> Vec<(&'static str, &str)> {
  let mut out = vec![(PROTOCOL_HEADER, VERSION)];
  let method = message["method"].as_str().unwrap_or_default();
  out.push((METHOD_HEADER, method));
  if method == "tools/call" {
    out.push((
      NAME_HEADER,
      message["params"]["name"].as_str().unwrap_or_default(),
    ));
  }
  out
}

/// The same, encoded for the wire. Empty for a request of an older revision.
pub fn headers_for(message: &Value) -> Vec<(&'static str, String)> {
  if named(message) != Some(VERSION) {
    return Vec::new();
  }
  repeated(message)
    .into_iter()
    .map(|(name, value)| {
      let plain = value.bytes().all(|b| b.is_ascii_graphic());
      let value = if plain {
        value.to_string()
      } else {
        format!("=?base64?{}?=", STANDARD.encode(value))
      };
      (name, value)
    })
    .collect()
}

/// Whether `message` speaks this revision, and is complete. `headers` is
/// `None` on stdio.
pub fn check(message: &Value, headers: Option<&HeaderMap>) -> Result<bool, Refusal> {
  let in_header = headers.and_then(|headers| header(headers, PROTOCOL_HEADER));
  for version in [named(message), in_header.as_deref()].into_iter().flatten() {
    if !versions().contains(&version) {
      return Err(unsupported(version));
    }
  }
  if named(message) != Some(VERSION) && in_header.as_deref() != Some(VERSION) {
    return Ok(false);
  }
  // A notification has no reply that could say what is wrong with it.
  if message.get("id").is_none() {
    return Ok(true);
  }
  if named(message).is_none() {
    return Err(Refusal::new(
      INVALID_PARAMS,
      format!("params._meta needs {VERSION_KEY:?}."),
    ));
  }
  if !message["params"]["_meta"][CAPABILITIES_KEY].is_object() {
    return Err(Refusal::new(
      INVALID_PARAMS,
      format!("params._meta needs {CAPABILITIES_KEY:?}, an object that can be empty."),
    ));
  }
  let Some(headers) = headers else {
    return Ok(true);
  };
  for (name, value) in repeated(message) {
    if header(headers, name).as_deref() != Some(value) {
      return Err(Refusal::new(
        HEADER_MISMATCH,
        format!("Header mismatch: the {name} header is missing or is not {value:?}."),
      ));
    }
  }
  Ok(true)
}

/// A final result, with the server that gave it.
pub fn complete(mut result: Value) -> Value {
  result["resultType"] = json!("complete");
  result["_meta"] = json!({ SERVER_KEY: server_info() });
  result
}

/// A final result that a client may keep.
pub fn cacheable(mut result: Value) -> Value {
  result["ttlMs"] = json!(LIST_TTL_MS);
  result["cacheScope"] = json!("public");
  complete(result)
}

/// The answer to `server/discover`.
pub fn discovery(instructions: &str) -> Value {
  cacheable(json!({
    "supportedVersions": versions(),
    "capabilities": { "tools": {} },
    "instructions": instructions,
  }))
}

#[cfg(test)]
mod tests {
  use super::*;

  fn request(method: &str, mut params: Value) -> Value {
    params["_meta"] = json!({ VERSION_KEY: VERSION, CAPABILITIES_KEY: {} });
    json!({ "jsonrpc": "2.0", "id": 1, "method": method, "params": params })
  }

  fn headers(list: &[(&'static str, String)]) -> HeaderMap {
    list
      .iter()
      .map(|(name, value)| {
        (
          axum::http::HeaderName::from_static(name),
          value.parse().expect("value"),
        )
      })
      .collect()
  }

  #[test]
  fn a_request_with_its_own_headers_passes() {
    for name in ["tap", "zażółć"] {
      let call = request("tools/call", json!({ "name": name }));
      let sent = headers(&headers_for(&call));
      assert_eq!(check(&call, Some(&sent)), Ok(true), "{name}");
      assert_eq!(check(&call, None), Ok(true), "stdio has no headers");
    }
  }

  #[test]
  fn a_header_that_is_missing_or_wrong_is_refused() {
    let call = request("tools/call", json!({ "name": "tap" }));
    let all = headers_for(&call);
    for left_out in [METHOD_HEADER, NAME_HEADER] {
      let some: Vec<_> = all
        .iter()
        .filter(|(name, _)| *name != left_out)
        .cloned()
        .collect();
      let refusal = check(&call, Some(&headers(&some))).expect_err(left_out);
      assert_eq!(refusal.code, HEADER_MISMATCH);
    }
    let other = request("tools/call", json!({ "name": "swipe" }));
    assert!(check(&other, Some(&headers(&all))).is_err());
  }

  #[test]
  fn an_unknown_version_gets_the_known_ones() {
    let mut list = request("tools/list", json!({}));
    list["params"]["_meta"][VERSION_KEY] = json!("1900-01-01");
    let refusal = check(&list, None).expect_err("unknown");
    assert_eq!(refusal.code, UNSUPPORTED_VERSION);
    let error = refusal.to_json(&json!(1));
    assert_eq!(error["error"]["data"]["requested"], "1900-01-01");
    assert_eq!(error["error"]["data"]["supported"][0], VERSION);
  }

  #[test]
  fn an_older_request_is_not_of_this_revision() {
    let list = json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" });
    assert_eq!(check(&list, None), Ok(false));
    assert!(headers_for(&list).is_empty());
    let sent = headers(&[(PROTOCOL_HEADER, "2025-06-18".to_string())]);
    assert_eq!(check(&list, Some(&sent)), Ok(false));
    let sent = headers(&[(PROTOCOL_HEADER, VERSION.to_string())]);
    assert_eq!(
      check(&list, Some(&sent)).expect_err("no _meta").code,
      INVALID_PARAMS
    );
  }
}
