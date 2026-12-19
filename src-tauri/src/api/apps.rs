//! Agent tools for apps and files. Each one calls the command the Apps
//! screen calls.

use super::app::{device, to_json};
use super::backend::{ApiError, Outcome};
use super::tools::{
  Effect, ParseError, Tool, args, device_id, object, require_absolute, require_text,
};
use crate::adb::install::PackageFilter;
use crate::commands;
use serde::Deserialize;
use serde_json::{Value, json};
use tauri::{AppHandle, Manager};

pub const NAMES: &[&str] = &[
  "list_apps",
  "launch_app",
  "uninstall_app",
  "push_file",
  "pull_file",
];

#[derive(Debug, Clone, PartialEq)]
pub enum AppsOp {
  List(ListArgs),
  Launch(LaunchArgs),
  Uninstall(UninstallArgs),
  Push(PushArgs),
  Pull(PullArgs),
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ListArgs {
  pub device_id: String,
  #[serde(default)]
  pub filter: Option<PackageFilter>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LaunchArgs {
  pub device_id: String,
  pub package: String,
  /// An activity, such as `.MainActivity`. The launcher activity when none.
  #[serde(default)]
  pub component: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UninstallArgs {
  pub device_id: String,
  pub package: String,
  #[serde(default)]
  pub keep_data: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PushArgs {
  pub device_id: String,
  pub local_path: String,
  pub remote_path: String,
  #[serde(default)]
  pub overwrite: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PullArgs {
  pub device_id: String,
  pub remote_path: String,
  pub local_path: String,
  #[serde(default)]
  pub overwrite: bool,
}

pub fn parse(name: &str, value: Value) -> Result<AppsOp, ParseError> {
  Ok(match name {
    "list_apps" => AppsOp::List(args(name, value)?),
    "launch_app" => {
      let a: LaunchArgs = args(name, value)?;
      require_text("package", &a.package)?;
      AppsOp::Launch(a)
    }
    "uninstall_app" => {
      let a: UninstallArgs = args(name, value)?;
      require_text("package", &a.package)?;
      AppsOp::Uninstall(a)
    }
    "push_file" => {
      let a: PushArgs = args(name, value)?;
      require_absolute("local_path", &a.local_path)?;
      require_text("remote_path", &a.remote_path)?;
      AppsOp::Push(a)
    }
    "pull_file" => {
      let a: PullArgs = args(name, value)?;
      require_text("remote_path", &a.remote_path)?;
      require_absolute("local_path", &a.local_path)?;
      AppsOp::Pull(a)
    }
    other => return Err(ParseError::UnknownTool(other.to_string())),
  })
}

fn package() -> Value {
  json!({ "type": "string", "description": "Package name, such as com.android.settings." })
}

pub fn tools() -> Vec<Tool> {
  vec![
    Tool {
      name: "list_apps",
      title: "List apps",
      description: "List the packages installed on a running device.",
      effect: Effect::ReadOnly,
      idempotent: true,
      input_schema: object(
        json!({
          "device_id": device_id(),
          "filter": {
            "type": "string",
            "enum": ["all", "third_party", "system", "disabled", "enabled"],
            "description": "third_party: installed by a user or adb. Default all.",
          },
        }),
        &["device_id"],
      ),
    },
    Tool {
      name: "launch_app",
      title: "Launch app",
      description: "Start an app at its launcher activity, or at component when given.",
      effect: Effect::Write,
      idempotent: false,
      input_schema: object(
        json!({
          "device_id": device_id(),
          "package": package(),
          "component": { "type": "string", "description": "Activity, such as .MainActivity." },
        }),
        &["device_id", "package"],
      ),
    },
    Tool {
      name: "uninstall_app",
      title: "Uninstall app",
      description: "Remove an app and, unless keep_data is true, its data.",
      effect: Effect::Destructive,
      idempotent: true,
      input_schema: object(
        json!({
          "device_id": device_id(),
          "package": package(),
          "keep_data": { "type": "boolean" },
        }),
        &["device_id", "package"],
      ),
    },
    Tool {
      name: "push_file",
      title: "Push file",
      description: "Copy a file or folder from this computer to the device. A file on the device with the same path is replaced only when overwrite is true; otherwise the reply is {\"status\":\"exists\"} with its path.",
      effect: Effect::Write,
      idempotent: true,
      input_schema: object(
        json!({
          "device_id": device_id(),
          "local_path": { "type": "string", "description": "Absolute path on this computer." },
          "remote_path": { "type": "string", "description": "Path on the device, such as /sdcard/Download/a.txt." },
          "overwrite": { "type": "boolean", "description": "Replace a file at the target path. Default false." },
        }),
        &["device_id", "local_path", "remote_path"],
      ),
    },
    Tool {
      name: "pull_file",
      title: "Pull file",
      description: "Copy a file or folder from the device to this computer. A local file with the same path is replaced only when overwrite is true; otherwise the reply is {\"status\":\"exists\"} with its path.",
      effect: Effect::Write,
      idempotent: true,
      input_schema: object(
        json!({
          "device_id": device_id(),
          "remote_path": { "type": "string", "description": "Path on the device." },
          "local_path": { "type": "string", "description": "Absolute path on this computer." },
          "overwrite": { "type": "boolean", "description": "Replace a file at the target path. Default false." },
        }),
        &["device_id", "remote_path", "local_path"],
      ),
    },
  ]
}

pub async fn run(app: &AppHandle, op: AppsOp) -> Result<Outcome, ApiError> {
  match op {
    AppsOp::List(a) => {
      let id = device(app, &a.device_id)?.id;
      to_json(
        commands::list_packages(id, a.filter, None, app.state())
          .await
          .map_err(ApiError::from_command)?,
      )
    }
    AppsOp::Launch(a) => {
      let id = device(app, &a.device_id)?.id;
      to_json(
        commands::launch_package(id, a.package, a.component, None, app.state())
          .await
          .map_err(ApiError::from_command)?,
      )
    }
    AppsOp::Uninstall(a) => {
      let id = device(app, &a.device_id)?.id;
      to_json(
        commands::uninstall_package(id, a.package, Some(a.keep_data), app.state())
          .await
          .map_err(ApiError::from_command)?,
      )
    }
    AppsOp::Push(a) => {
      let id = device(app, &a.device_id)?.id;
      to_json(
        commands::push_file(
          app.clone(),
          id,
          a.local_path,
          a.remote_path,
          None,
          Some(a.overwrite),
          app.state(),
        )
        .await
        .map_err(ApiError::from_command)?,
      )
    }
    AppsOp::Pull(a) => {
      let id = device(app, &a.device_id)?.id;
      to_json(
        commands::pull_file(
          app.clone(),
          id,
          a.remote_path,
          a.local_path,
          None,
          Some(a.overwrite),
          app.state(),
        )
        .await
        .map_err(ApiError::from_command)?,
      )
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
  fn host_paths_are_absolute_and_filters_are_known() {
    let relative = json!({"device_id": "d", "local_path": "a.txt", "remote_path": "/sdcard/a.txt"});
    assert!(parse("push_file", relative).is_err());
    assert!(
      parse(
        "list_apps",
        json!({"device_id": "d", "filter": "third_party"})
      )
      .is_ok()
    );
    assert!(parse("list_apps", json!({"device_id": "d", "filter": "mine"})).is_err());
    assert!(parse("launch_app", json!({"device_id": "d", "package": ""})).is_err());
  }
}
