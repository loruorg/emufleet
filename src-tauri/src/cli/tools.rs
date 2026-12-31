//! `emufleet tools` and `emufleet call`: every API tool from a shell.

use super::{Args, Failure, app, print, print_json, usage};
use crate::api::tools::{self as api, TOOLS, Tool};
use serde_json::{Map, Value, json};
use std::io::Read;

/// The nearest tool name, for a typing error.
fn closest(name: &str) -> Option<&'static str> {
  let words = |text: &str| -> Vec<String> { text.split('_').map(str::to_string).collect() };
  let asked = words(name);
  TOOLS
    .iter()
    .map(|tool| {
      let shared = words(tool.name)
        .iter()
        .filter(|word| asked.contains(word))
        .count();
      (shared, tool.name)
    })
    .filter(|(shared, _)| *shared > 0)
    .max_by_key(|(shared, name)| (*shared, std::cmp::Reverse(name.len())))
    .map(|(_, name)| name)
}

fn find(name: &str) -> Result<&'static Tool, Failure> {
  // MCP clients show names with a prefix, and shells like dashes.
  let plain = name.replace('-', "_");
  api::find(&plain).ok_or_else(|| {
    let hint = closest(&plain).map_or(String::new(), |tool| format!(" The closest is {tool}."));
    usage(format!(
      "No tool is named {name}.{hint} `emufleet tools` lists them."
    ))
  })
}

pub fn list(mut args: Args) -> Result<(), Failure> {
  let as_json = args.flag("--json");
  let name = args.next();
  args.done()?;
  match name {
    Some(name) => print_json(&find(&name)?.to_json()),
    None if as_json => print_json(&json!(TOOLS.iter().map(Tool::to_json).collect::<Vec<_>>())),
    None => {
      let width = TOOLS.iter().map(|tool| tool.name.len()).max().unwrap_or(0);
      for tool in TOOLS.iter() {
        let line = tool.description.split(". ").next().unwrap_or_default();
        print(&format!(
          "{:width$}  {}\n",
          tool.name,
          line.trim_end_matches('.')
        ));
      }
    }
  }
  Ok(())
}

/// The arguments of a call: a JSON object, or `-` for one on stdin.
fn arguments(given: Option<&str>) -> Result<Map<String, Value>, Failure> {
  let text = match given {
    None => return Ok(Map::new()),
    Some("-") => {
      let mut text = String::new();
      std::io::stdin()
        .read_to_string(&mut text)
        .map_err(|e| Failure::Failed(format!("Could not read stdin: {e}")))?;
      text
    }
    Some(text) => text.to_string(),
  };
  match serde_json::from_str(&text) {
    Ok(Value::Object(fields)) => Ok(fields),
    Ok(_) => Err(usage(
      "The arguments must be a JSON object, such as '{\"device_id\": \"Pixel 10\"}'.",
    )),
    Err(e) => Err(usage(format!("The arguments are not valid JSON: {e}."))),
  }
}

/// A screenshot goes to a file: the image as text would fill the context of
/// an agent. `folder` is used when the call names none.
fn into_file(tool: &Tool, mut fields: Map<String, Value>, folder: &str) -> Map<String, Value> {
  let saves = &tool.input_schema["properties"]["save_to_directory"];
  if saves.is_object() {
    fields
      .entry("save_to_directory")
      .or_insert_with(|| Value::String(folder.to_string()));
  }
  fields
}

pub async fn call(mut args: Args) -> Result<(), Failure> {
  let name = args
    .next()
    .ok_or_else(|| usage("Name the tool to run, such as `emufleet call list_devices`."))?;
  let given = args.next();
  args.done()?;
  let tool = find(&name)?;
  let folder = std::env::current_dir()
    .map(|dir| dir.to_string_lossy().into_owned())
    .unwrap_or_default();
  let fields = into_file(tool, arguments(given.as_deref())?, &folder);
  // The same check as in the app, before anything starts.
  api::parse(tool.name, Value::Object(fields.clone())).map_err(|e| {
    usage(format!(
      "{}. `emufleet tools {}` shows the arguments.",
      e.to_string().trim_end_matches('.'),
      tool.name
    ))
  })?;
  let app = app::connect().await?;
  let answer = app
    .post(&format!("/v1/tools/{}", tool.name), &Value::Object(fields))
    .await?
    .into_result()?;
  print_json(&answer);
  Ok(())
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn a_tool_is_found_with_dashes_and_a_wrong_name_gets_a_hint() {
    assert_eq!(find("list-devices").expect("tool").name, "list_devices");
    let Err(Failure::Usage(message)) = find("take_screenshot") else {
      panic!("no such tool");
    };
    assert!(message.contains("The closest is screenshot."), "{message}");
  }

  #[test]
  fn arguments_are_a_json_object() {
    assert!(arguments(None).expect("none").is_empty());
    assert_eq!(arguments(Some(r#"{"x": 1}"#)).expect("object")["x"], 1);
    assert!(arguments(Some("[1]")).is_err());
    assert!(arguments(Some("{x}")).is_err());
  }

  #[test]
  fn a_screenshot_is_saved_unless_the_call_names_a_folder() {
    for name in ["screenshot", "screenshot_computer_app"] {
      let shot = api::find(name).expect("tool");
      let fields = into_file(shot, Map::new(), "/work");
      assert_eq!(fields["save_to_directory"], "/work", "{name}");
      let named = arguments(Some(r#"{"save_to_directory": "/shots"}"#)).expect("object");
      let fields = into_file(shot, named, "/work");
      assert_eq!(fields["save_to_directory"], "/shots", "{name}");
    }
    let tap = api::find("tap").expect("tool");
    assert!(into_file(tap, Map::new(), "/work").is_empty());
  }
}
