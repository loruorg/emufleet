//! `docs/tools.md` and `docs/openapi.json`, written from the tool table.
//!
//! A test compares the files with the table, so the docs cannot fall behind
//! the code. After a change to a tool:
//!
//! ```sh
//! UPDATE_DOCS=1 cargo test --lib api::reference
//! ```

use super::rest::openapi_document;
use super::tools::{TOOLS, Tool};
use super::{config::DEFAULT_PORT, tools};
use serde_json::Value;
use std::fmt::Write as _;

/// The tools by subject, in the order of `docs/mcp.md`.
const AREAS: &[(&str, &[&str])] = &[
  (
    "Android apps on this computer",
    &[
      "list_computer_apps",
      "set_up_computer_apps",
      "add_computer_app",
      "open_computer_app",
      "control_computer_app",
      "screenshot_computer_app",
      "update_computer_app",
      "duplicate_computer_app",
      "close_computer_app",
      "remove_computer_app",
    ],
  ),
  (
    "Devices",
    &[
      "list_devices",
      "get_device",
      "create_device",
      "start_device",
      "wait_for_boot",
      "stop_device",
      "restart_device",
      "pause_device",
      "resume_device",
      "open_window",
      "clone_device",
      "wipe_device",
      "delete_device",
    ],
  ),
  (
    "Images and profiles",
    &["list_images", "install_image", "list_device_profiles"],
  ),
  (
    "Screen and input",
    &[
      "screenshot",
      "tap",
      "swipe",
      "type_text",
      "press_key",
      "rotate",
      "shake_device",
      "open_url",
      "start_recording",
      "stop_recording",
    ],
  ),
  (
    "Apps and files",
    &[
      "install_apk",
      "list_apps",
      "launch_app",
      "uninstall_app",
      "push_file",
      "pull_file",
      "import_media",
      "set_folder",
    ],
  ),
  ("Shell and logs", &["shell", "logcat_tail"]),
  (
    "Hardware",
    &[
      "battery",
      "list_sensors",
      "set_sensor",
      "set_location",
      "set_network",
      "set_eco_mode",
    ],
  ),
  (
    "Snapshots",
    &[
      "list_snapshots",
      "save_snapshot",
      "load_snapshot",
      "delete_snapshot",
    ],
  ),
  (
    "Network",
    &[
      "add_port_forward",
      "list_routes",
      "add_proxy",
      "import_routes",
      "check_route",
      "assign_route",
      "get_device_route",
      "delete_route",
    ],
  ),
  (
    "Macros",
    &[
      "list_macros",
      "get_macro",
      "create_macro",
      "run_macro",
      "macro_status",
      "stop_macro",
      "delete_macro",
    ],
  ),
];

/// A longer list of values stays in the schema.
const ENUM_SHOWN: usize = 8;

const INTRO: &str = "\
# Tool reference

EmuFleet has 71 tools. An MCP client calls one with `tools/call`, and a script
calls the same one with `POST /v1/tools/{name}` and the arguments as JSON:

```sh
curl -s -H \"Authorization: Bearer $(cat \"$TOKEN_FILE\")\" \\
  -d '{\"device_id\": \"Pixel 10\", \"x\": 0.5, \"y\": 0.9}' \\
  http://127.0.0.1:47321/v1/tools/tap
```

`device_id` takes a device id or the exact display name. A tool refuses an
argument that it does not have. [openapi.json](openapi.json) has the full JSON
Schema of each tool, and [HTTP API](api.md) the limits.
";

fn number(value: &Value) -> Option<String> {
  value.is_number().then(|| value.to_string())
}

fn range(schema: &Value) -> String {
  match (number(&schema["minimum"]), number(&schema["maximum"])) {
    (Some(min), Some(max)) => format!(", {min} to {max}"),
    (Some(min), None) => format!(", {min} or more"),
    (None, Some(max)) => format!(", {max} at most"),
    (None, None) => String::new(),
  }
}

/// The type of one argument in words.
fn type_of(schema: &Value) -> String {
  if let Some(options) = schema["oneOf"].as_array() {
    let options: Vec<String> = options.iter().map(type_of).collect();
    return options.join(", or ");
  }
  if let Some(values) = schema["enum"].as_array() {
    if values.len() > ENUM_SHOWN {
      return "string, one of the values in the schema".to_string();
    }
    let values: Vec<String> = values
      .iter()
      .filter_map(Value::as_str)
      .map(|value| format!("`{value}`"))
      .collect();
    return values.join(", ");
  }
  let kind = match &schema["type"] {
    Value::Array(kinds) => {
      let kinds: Vec<&str> = kinds.iter().filter_map(Value::as_str).collect();
      return kinds.join(" or ");
    }
    kind => kind.as_str().unwrap_or("any"),
  };
  match kind {
    "array" => match schema["items"]["type"].as_str() {
      Some(items) => format!("array of {items}s"),
      None => "array of objects".to_string(),
    },
    "object" => {
      let keys: Vec<String> = schema["properties"]
        .as_object()
        .into_iter()
        .flat_map(|properties| properties.keys())
        .map(|key| format!("`{key}`"))
        .collect();
      if keys.is_empty() {
        return "object".to_string();
      }
      format!("object with {}", keys.join(" and "))
    }
    "string" => match schema["maxLength"].as_u64() {
      Some(max) => format!("string, {max} characters at most"),
      None => "string".to_string(),
    },
    other => format!("{other}{}", range(schema)),
  }
}

fn describe(tool: &Tool) -> String {
  let json = tool.to_json();
  let mut out = format!("\n### {}\n\n{}", tool.name, tool.description);
  if json["annotations"]["readOnlyHint"] == true {
    out.push_str(" Changes nothing.");
  } else if json["annotations"]["destructiveHint"] == true {
    out.push_str(" Marked destructive.");
  }
  out.push('\n');
  let Some(arguments) = tool.input_schema["properties"]
    .as_object()
    .filter(|arguments| !arguments.is_empty())
  else {
    out.push_str("\nNo arguments.\n");
    return out;
  };
  let required: Vec<&str> = tool.input_schema["required"]
    .as_array()
    .into_iter()
    .flatten()
    .filter_map(Value::as_str)
    .collect();
  out.push_str("\n| Argument | Type and meaning |\n|---|---|\n");
  // The required ones first, in the order the tool names them.
  let optional = arguments
    .keys()
    .map(String::as_str)
    .filter(|name| !required.contains(name));
  for name in required.iter().copied().chain(optional) {
    let schema = &arguments[name];
    let need = if required.contains(&name) {
      ", required"
    } else {
      ""
    };
    let meaning = schema["description"]
      .as_str()
      .map_or(String::new(), |text| format!(" {text}"));
    let _ = writeln!(
      out,
      "| `{name}` | {}{need}.{} |",
      type_of(schema).replace('|', "\\|"),
      meaning.replace('|', "\\|"),
    );
  }
  out
}

fn tools_markdown() -> String {
  let mut out = INTRO.to_string();
  for (area, names) in AREAS {
    let _ = write!(out, "\n## {area}\n");
    for tool in names.iter().filter_map(|name| tools::find(name)) {
      out.push_str(&describe(tool));
    }
  }
  out
}

fn check(file: &str, wanted: &str) {
  let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
    .join("../docs")
    .join(file);
  if std::env::var_os("UPDATE_DOCS").is_some() {
    std::fs::write(&path, wanted).expect("write the docs file");
  }
  let found = std::fs::read_to_string(&path)
    .unwrap_or_default()
    .replace("\r\n", "\n");
  assert!(
    found == wanted,
    "docs/{file} does not match the tools. Run: UPDATE_DOCS=1 cargo test --lib api::reference"
  );
}

#[test]
fn every_tool_is_in_one_area() {
  let mut listed: Vec<&str> = AREAS
    .iter()
    .flat_map(|(_, names)| *names)
    .copied()
    .collect();
  let mut all: Vec<&str> = TOOLS.iter().map(|tool| tool.name).collect();
  listed.sort_unstable();
  all.sort_unstable();
  assert_eq!(listed, all);
  assert!(INTRO.contains(&format!("has {} tools", all.len())));
}

#[test]
fn the_tool_reference_is_current() {
  check("tools.md", &tools_markdown());
}

#[test]
fn the_openapi_file_is_current() {
  let document = serde_json::to_string_pretty(&openapi_document(DEFAULT_PORT)).expect("json");
  check("openapi.json", &format!("{document}\n"));
}
