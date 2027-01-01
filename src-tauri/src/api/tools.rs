//! The operations the API offers, once, for both REST and MCP.
//!
//! Each operation is a tool: a name, a JSON Schema for its arguments, and
//! annotations. An MCP `tools/call` names a tool directly. A REST route names
//! one too, and passes its path parameters and body as the arguments. Both
//! then go through [`parse`], so the two surfaces cannot drift apart.

use super::compat::{self, CompatOp};
use super::phones::{self, PhoneOp};
use super::routes::{self, RouteOp};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use std::sync::LazyLock;

/// One call, parsed and validated.
#[derive(Debug, Clone, PartialEq)]
pub enum Op {
  Compat(CompatOp),
  Phones(PhoneOp),
  Routes(RouteOp),
  /// `POST /v1/api/off`: works also where a second start of the app cannot
  /// reach the first, such as a machine without a session bus.
  ApiOff,
}

/// For tools that take no arguments: anything but `{}` or nothing is refused.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct NoArgs {}

/// Why a call could not be turned into an [`Op`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ParseError {
  UnknownTool(String),
  Invalid(String),
}

impl std::fmt::Display for ParseError {
  fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    match self {
      Self::UnknownTool(name) => write!(f, "Unknown tool: {name}"),
      Self::Invalid(message) => f.write_str(message),
    }
  }
}

pub(super) fn args<T: DeserializeOwned>(tool: &str, value: Value) -> Result<T, ParseError> {
  let value = if value.is_null() { json!({}) } else { value };
  serde_json::from_value(value)
    .map_err(|e| ParseError::Invalid(format!("Invalid arguments for {tool}: {e}")))
}

pub(super) fn invalid(message: impl Into<String>) -> ParseError {
  ParseError::Invalid(message.into())
}

pub(super) fn require_text(field: &str, value: &str) -> Result<(), ParseError> {
  if value.trim().is_empty() {
    return Err(invalid(format!("{field} must not be empty.")));
  }
  Ok(())
}

pub(super) fn require_absolute(field: &str, value: &str) -> Result<(), ParseError> {
  require_text(field, value)?;
  if !std::path::Path::new(value).is_absolute() {
    return Err(invalid(format!(
      "{field} must be an absolute path on this computer."
    )));
  }
  Ok(())
}

/// Turn a tool name and its JSON arguments into a validated [`Op`].
pub fn parse(name: &str, value: Value) -> Result<Op, ParseError> {
  match name {
    name if compat::NAMES.contains(&name) => compat::parse(name, value).map(Op::Compat),
    name if phones::NAMES.contains(&name) => phones::parse(name, value).map(Op::Phones),
    name if routes::NAMES.contains(&name) => routes::parse(name, value).map(Op::Routes),
    other => Err(ParseError::UnknownTool(other.to_string())),
  }
}

/// What a tool does to the machine, for the MCP annotations.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Effect {
  ReadOnly,
  Write,
  Destructive,
}

/// One entry of `tools/list`.
#[derive(Debug, Clone)]
pub struct Tool {
  pub name: &'static str,
  pub title: &'static str,
  pub description: &'static str,
  pub effect: Effect,
  pub idempotent: bool,
  pub input_schema: Value,
}

impl Tool {
  /// The `tools/list` shape.
  pub fn to_json(&self) -> Value {
    json!({
      "name": self.name,
      "title": self.title,
      "description": self.description,
      "inputSchema": self.input_schema,
      "annotations": {
        "title": self.title,
        "readOnlyHint": self.effect == Effect::ReadOnly,
        "destructiveHint": self.effect == Effect::Destructive,
        "idempotentHint": self.idempotent,
        "openWorldHint": false,
      },
    })
  }
}

pub(super) fn object(properties: Value, required: &[&str]) -> Value {
  json!({
    "type": "object",
    "properties": properties,
    "required": required,
    "additionalProperties": false,
  })
}

/// Every tool, in the order `tools/list` returns them.
pub static TOOLS: LazyLock<Vec<Tool>> =
  LazyLock::new(|| [compat::tools(), phones::tools(), routes::tools()].concat());

pub fn find(name: &str) -> Option<&'static Tool> {
  TOOLS.iter().find(|tool| tool.name == name)
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn every_tool_parses_with_its_minimal_arguments() {
    let minimal = |tool: &Tool| -> Value {
      let mut args = serde_json::Map::new();
      for key in tool.input_schema["required"].as_array().expect("required") {
        let key = key.as_str().expect("key");
        let absolute = if cfg!(windows) { "C:\\a.apk" } else { "/a.apk" };
        let value = match key {
          "paths" => json!([absolute]),
          _ => json!("x"),
        };
        args.insert(key.to_string(), value);
      }
      if tool.name == "set_up_computer_apps" {
        args.insert("accept_license".into(), json!(true));
      }
      if tool.name == "move_phone" {
        args.insert("action".into(), json!("stop"));
      }
      Value::Object(args)
    };
    for tool in TOOLS.iter() {
      parse(tool.name, minimal(tool)).unwrap_or_else(|e| panic!("{}: {e}", tool.name));
    }
  }

  #[test]
  fn the_tool_names_are_unique() {
    let mut names: Vec<&str> = TOOLS.iter().map(|t| t.name).collect();
    names.sort_unstable();
    names.dedup();
    assert_eq!(names.len(), TOOLS.len());
  }

  #[test]
  fn destructive_and_read_only_annotations_are_set() {
    let annotations = |name: &str| find(name).expect(name).to_json()["annotations"].clone();
    for name in [
      "remove_computer_app",
      "control_computer_app",
      "remove_phone",
      "renew_phone_identifiers",
      "delete_route",
    ] {
      assert_eq!(annotations(name)["destructiveHint"], json!(true), "{name}");
      assert_eq!(annotations(name)["readOnlyHint"], json!(false), "{name}");
    }
    for name in [
      "list_computer_apps",
      "screenshot_computer_app",
      "list_routes",
    ] {
      assert_eq!(annotations(name)["readOnlyHint"], json!(true), "{name}");
      assert_eq!(annotations(name)["destructiveHint"], json!(false), "{name}");
    }
  }

  #[test]
  fn unknown_tools_and_fields_are_refused() {
    assert_eq!(
      parse("format_disk", json!({})),
      Err(ParseError::UnknownTool("format_disk".into()))
    );
    for args in [json!({ "app_id": "a", "extra": 1 }), json!({})] {
      let parsed = parse("open_computer_app", args);
      assert!(matches!(parsed, Err(ParseError::Invalid(_))), "{parsed:?}");
    }
    let none = parse("list_computer_apps", Value::Null);
    assert_eq!(none, Ok(Op::Compat(CompatOp::List)));
  }
}
