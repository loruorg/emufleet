//! Agent tools to pause and resume a device, shake it, and open a link in it.
//! Each one calls the command the interface calls.

use super::app::{device, to_json};
use super::backend::{ApiError, Outcome};
use super::tools::{Effect, ParseError, Tool, args, device_id, invalid, object};
use crate::commands;
use crate::extras::link;
use serde::Deserialize;
use serde_json::{Value, json};
use tauri::{AppHandle, Manager};

pub const NAMES: &[&str] = &["pause_device", "resume_device", "shake_device", "open_url"];

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ExtrasOp {
  Pause(DeviceArgs),
  Resume(DeviceArgs),
  Shake(DeviceArgs),
  OpenUrl(UrlArgs),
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
}
