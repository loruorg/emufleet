//! The agent tool for the folder that an emulator shares with this computer.

use super::app::{device, to_json};
use super::backend::{ApiError, Outcome};
use super::tools::{Effect, ParseError, Tool, args, device_id, object, require_absolute};
use crate::folder::{self, Answer, DeviceFolder};
use serde::{Deserialize, Deserializer};
use serde_json::{Value, json};
use tauri::AppHandle;

pub const NAMES: &[&str] = &["set_folder"];

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FolderArgs {
  pub device_id: String,
  /// Left out: the folder stays. `null`: it goes.
  #[serde(default, deserialize_with = "given")]
  pub path: Option<Option<String>>,
  #[serde(default)]
  pub confirm: bool,
  #[serde(default)]
  pub delete_in_android: bool,
}

fn given<'de, D: Deserializer<'de>>(value: D) -> Result<Option<Option<String>>, D::Error> {
  Option::deserialize(value).map(Some)
}

pub fn parse(name: &str, value: Value) -> Result<FolderArgs, ParseError> {
  let a: FolderArgs = args(name, value)?;
  if let Some(Some(path)) = &a.path {
    require_absolute("path", path)?;
  }
  Ok(a)
}

pub fn tools() -> Vec<Tool> {
  vec![Tool {
    name: "set_folder",
    title: "Set folder",
    description: "Give a device a folder of this computer. In Android it is /sdcard/Computer, and while the device runs, new, changed and deleted files go both ways within seconds. A file deleted in Android goes to this computer's trash. path null takes the folder away and deletes nothing. Without path, returns the folder and its state.",
    effect: Effect::Write,
    idempotent: true,
    input_schema: object(
      json!({
        "device_id": device_id(),
        "path": { "type": ["string", "null"], "description": "Absolute path of a folder, or null for no folder." },
        "confirm": { "type": "boolean", "description": "Yes to what the message asks: copy a very large folder, or copy the files back after the folder became empty." },
        "delete_in_android": { "type": "boolean", "description": "The folder is empty on purpose: delete its files in Android too." },
      }),
      &["device_id"],
    ),
  }]
}

fn answer(folder: &DeviceFolder) -> Value {
  json!({
    "device_id": folder.device_id,
    "path": folder.path,
    "android_path": folder.android_path,
    "status": folder.status,
    "message": folder.status.sentence(),
  })
}

pub async fn run(app: &AppHandle, a: FolderArgs) -> Result<Outcome, ApiError> {
  let id = device(app, &a.device_id)?.id;
  if let Some(path) = a.path {
    folder::set(app, &id, path)
      .await
      .map_err(ApiError::from_command)?;
  }
  if a.confirm || a.delete_in_android {
    let answer = if a.delete_in_android {
      Answer::Delete
    } else {
      Answer::Yes
    };
    folder::confirm(app, &id, answer).map_err(ApiError::from_command)?;
  }
  to_json(answer(&folder::get(app, &id)))
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn no_path_reads_and_null_takes_the_folder_away() {
    let read = parse("set_folder", json!({"device_id": "d"})).expect("read");
    assert_eq!((read.path, read.confirm), (None, false));
    let clear = parse("set_folder", json!({"device_id": "d", "path": null})).expect("clear");
    assert_eq!(clear.path, Some(None));
    let absolute = if cfg!(windows) {
      "C:\\Photos"
    } else {
      "/Photos"
    };
    let set = parse("set_folder", json!({"device_id": "d", "path": absolute})).expect("set");
    assert_eq!(set.path, Some(Some(absolute.to_string())));
    assert!(parse("set_folder", json!({"device_id": "d", "path": "Photos"})).is_err());
    assert!(parse("set_folder", json!({"device_id": "d", "folder": "/x"})).is_err());
  }

  #[test]
  fn every_name_has_a_tool() {
    let names: Vec<&str> = tools().iter().map(|tool| tool.name).collect();
    assert_eq!(names, NAMES);
  }
}
