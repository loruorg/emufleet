//! Agent tools to pause and resume a device, shake it, open a link in it,
//! copy photos to its gallery, and turn eco mode on or off. Each one calls
//! the command the interface calls.

use super::app::{device, to_json};
use super::backend::{ApiError, Outcome};
use super::tools::{Effect, ParseError, Tool, args, device_id, invalid, object, require_absolute};
use crate::commands;
use crate::extras::link;
use serde::Deserialize;
use serde_json::{Value, json};
use tauri::{AppHandle, Manager};

pub const NAMES: &[&str] = &[
  "pause_device",
  "resume_device",
  "shake_device",
  "open_url",
  "import_media",
  "set_eco_mode",
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ExtrasOp {
  Pause(DeviceArgs),
  Resume(DeviceArgs),
  Shake(DeviceArgs),
  OpenUrl(UrlArgs),
  ImportMedia(MediaArgs),
  SetEcoMode(EcoArgs),
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DeviceArgs {
  pub device_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UrlArgs {
  pub device_id: String,
  pub url: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MediaArgs {
  pub device_id: String,
  /// Absolute host paths of files.
  pub paths: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EcoArgs {
  pub on: bool,
}

pub fn parse(name: &str, value: Value) -> Result<ExtrasOp, ParseError> {
  Ok(match name {
    "pause_device" => ExtrasOp::Pause(args(name, value)?),
    "resume_device" => ExtrasOp::Resume(args(name, value)?),
    "shake_device" => ExtrasOp::Shake(args(name, value)?),
    "open_url" => {
      let mut a: UrlArgs = args(name, value)?;
      a.url = link::validate(&a.url).map_err(invalid)?;
      ExtrasOp::OpenUrl(a)
    }
    "import_media" => {
      let a: MediaArgs = args(name, value)?;
      if a.paths.is_empty() {
        return Err(invalid("paths needs at least one file."));
      }
      if a.paths.len() > crate::extras::gallery::MAX_FILES {
        return Err(invalid(format!(
          "paths takes at most {} files.",
          crate::extras::gallery::MAX_FILES
        )));
      }
      for path in &a.paths {
        require_absolute("paths", path)?;
      }
      ExtrasOp::ImportMedia(a)
    }
    "set_eco_mode" => ExtrasOp::SetEcoMode(args(name, value)?),
    other => return Err(ParseError::UnknownTool(other.to_string())),
  })
}

fn device_only() -> Value {
  object(json!({ "device_id": device_id() }), &["device_id"])
}

pub fn tools() -> Vec<Tool> {
  vec![
    Tool {
      name: "pause_device",
      title: "Pause device",
      description: "Freeze a running device: the VM stops and keeps its state, and uses almost no CPU. adb commands to it fail until resume_device.",
      effect: Effect::Write,
      idempotent: true,
      input_schema: device_only(),
    },
    Tool {
      name: "resume_device",
      title: "Resume device",
      description: "Continue a paused device where it stopped.",
      effect: Effect::Write,
      idempotent: true,
      input_schema: device_only(),
    },
    Tool {
      name: "shake_device",
      title: "Shake device",
      description: "Shake a running device: a short accelerometer burst that apps read as a shake. The accelerometer then goes back to its reading.",
      effect: Effect::Write,
      idempotent: false,
      input_schema: device_only(),
    },
    Tool {
      name: "open_url",
      title: "Open URL",
      description: "Open a URL or a deep link in a running device, as a tap on the link would: an android.intent.action.VIEW intent. Fails when no app on the device opens it.",
      effect: Effect::Write,
      idempotent: false,
      input_schema: object(
        json!({
          "device_id": device_id(),
          "url": { "type": "string", "description": "A link with a scheme, such as https://example.com or myapp://product/42." },
        }),
        &["device_id", "url"],
      ),
    },
    Tool {
      name: "import_media",
      title: "Import media",
      description: "Copy host files to a running device. Photos and videos go to Pictures, Movies or DCIM/Camera and show in the gallery at once; other files go to Download. APKs and folders are skipped. Returns where each file went.",
      effect: Effect::Write,
      idempotent: true,
      input_schema: object(
        json!({
          "device_id": device_id(),
          "paths": { "type": "array", "items": { "type": "string" }, "minItems": 1, "maxItems": crate::extras::gallery::MAX_FILES, "description": "Absolute host paths of files." },
        }),
        &["device_id", "paths"],
      ),
    },
    Tool {
      name: "set_eco_mode",
      title: "Set eco mode",
      description: "Turn eco mode on or off. With eco mode on, a running device that no EmuFleet window shows gets a low process priority after 5 seconds, and its normal priority back when a window shows it.",
      effect: Effect::Write,
      idempotent: true,
      input_schema: object(json!({ "on": { "type": "boolean" } }), &["on"]),
    },
  ]
}

pub async fn run(app: &AppHandle, op: ExtrasOp) -> Result<Outcome, ApiError> {
  match op {
    ExtrasOp::Pause(a) => {
      let id = device(app, &a.device_id)?.id;
      commands::pause_device(id.clone(), app.clone())
        .await
        .map_err(ApiError::from_command)?;
      to_json(json!({ "device_id": id, "paused": true }))
    }
    ExtrasOp::Resume(a) => {
      let id = device(app, &a.device_id)?.id;
      commands::resume_device(id.clone(), app.clone())
        .await
        .map_err(ApiError::from_command)?;
      to_json(json!({ "device_id": id, "paused": false }))
    }
    ExtrasOp::Shake(a) => {
      let id = device(app, &a.device_id)?.id;
      commands::shake_device(id.clone(), app.state())
        .await
        .map_err(ApiError::from_command)?;
      to_json(json!({ "device_id": id, "shaken": true }))
    }
    ExtrasOp::OpenUrl(a) => {
      let id = device(app, &a.device_id)?.id;
      commands::open_device_link(id.clone(), a.url.clone(), app.state())
        .await
        .map_err(ApiError::from_command)?;
      to_json(json!({ "device_id": id, "opened": a.url }))
    }
    ExtrasOp::ImportMedia(a) => {
      let id = device(app, &a.device_id)?.id;
      to_json(
        commands::import_media(id, a.paths, app.state())
          .await
          .map_err(ApiError::from_command)?,
      )
    }
    ExtrasOp::SetEcoMode(a) => {
      let settings = commands::set_eco_mode(a.on).map_err(ApiError::from_command)?;
      let background: Vec<String> = commands::eco_levels()
        .into_iter()
        .filter(|row| row.level == crate::eco::Level::Background)
        .map(|row| row.id)
        .collect();
      to_json(json!({ "eco_mode": settings.eco_mode, "background": background }))
    }
  }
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
  fn a_link_is_checked_before_it_reaches_a_device() {
    assert_eq!(
      parse(
        "open_url",
        json!({"device_id": "d", "url": " https://example.com/a?b=1 "})
      ),
      Ok(ExtrasOp::OpenUrl(UrlArgs {
        device_id: "d".into(),
        url: "https://example.com/a?b=1".into(),
      }))
    );
    for bad in ["", "example.com", "https://a b", "x\ny"] {
      assert!(
        parse("open_url", json!({"device_id": "d", "url": bad})).is_err(),
        "{bad:?}"
      );
    }
    assert!(parse("pause_device", json!({"device_id": "d", "extra": 1})).is_err());
  }

  #[test]
  fn media_paths_are_absolute_and_bounded() {
    let absolute = if cfg!(windows) { "C:\\a.png" } else { "/a.png" };
    assert!(
      parse(
        "import_media",
        json!({"device_id": "d", "paths": [absolute]})
      )
      .is_ok()
    );
    assert!(parse("import_media", json!({"device_id": "d", "paths": []})).is_err());
    assert!(
      parse(
        "import_media",
        json!({"device_id": "d", "paths": ["a.png"]})
      )
      .is_err()
    );
    let many: Vec<&str> = vec![absolute; crate::extras::gallery::MAX_FILES + 1];
    assert!(parse("import_media", json!({"device_id": "d", "paths": many})).is_err());
  }
}
