//! Agent tools for macros: list, read, create, delete, run, stop, status.
//!
//! A macro step's position is a fraction of the screen, from 0 to 1, as in
//! `tap`. Each device plays on its own screen size.

use super::app::{device, to_json};
use super::backend::{ApiError, Outcome};
use super::tools::{Effect, ParseError, Tool, args, invalid, object, require_text};
use crate::macros::device::{self as on_device, Where};
use crate::macros::model::{
  MAX_LOOPS, MAX_SPEED, MAX_STEPS, MIN_SPEED, Macro, PlayOptions, Repeat, Step, check_macro,
};
use crate::macros::record::recorder;
use crate::macros::runs::runs;
use crate::macros::store::{Draft, library};
use serde::Deserialize;
use serde_json::{Value, json};
use tauri::AppHandle;

pub const NAMES: &[&str] = &[
  "list_macros",
  "get_macro",
  "create_macro",
  "delete_macro",
  "run_macro",
  "stop_macro",
  "macro_status",
];

#[derive(Debug, Clone, PartialEq)]
pub enum MacroOp {
  List,
  Get(MacroArgs),
  Create(CreateArgs),
  Delete(MacroArgs),
  Run(RunArgs),
  Stop(StopArgs),
  Status(StatusArgs),
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct NoArgs {}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MacroArgs {
  pub macro_id: String,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CreateArgs {
  pub name: String,
  pub steps: Vec<Step>,
  #[serde(default)]
  pub shortcut: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RunArgs {
  pub macro_id: String,
  #[serde(default)]
  pub device_ids: Option<Vec<String>>,
  #[serde(default)]
  pub sync_group_id: Option<String>,
  #[serde(default)]
  pub all_running: bool,
  #[serde(default)]
  pub repeat: Option<u32>,
  #[serde(default)]
  pub until_stopped: bool,
  #[serde(default)]
  pub duration_ms: Option<u64>,
  #[serde(default)]
  pub speed: Option<f64>,
  #[serde(default)]
  pub gap_ms: Option<u64>,
}

impl RunArgs {
  fn options(&self) -> PlayOptions {
    let repeat = if self.until_stopped {
      Repeat::Forever
    } else if let Some(ms) = self.duration_ms {
      Repeat::For { ms }
    } else {
      Repeat::Times {
        count: self.repeat.unwrap_or(1),
      }
    };
    PlayOptions {
      speed: self.speed.unwrap_or(1.0),
      repeat,
      gap_ms: self.gap_ms.unwrap_or(0),
    }
  }
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StopArgs {
  #[serde(default)]
  pub run_id: Option<String>,
  #[serde(default)]
  pub device_ids: Option<Vec<String>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StatusArgs {
  #[serde(default)]
  pub run_id: Option<String>,
}

pub fn parse(name: &str, value: Value) -> Result<MacroOp, ParseError> {
  Ok(match name {
    "list_macros" => {
      let _: NoArgs = args(name, value)?;
      MacroOp::List
    }
    "get_macro" => MacroOp::Get(args(name, value)?),
    "delete_macro" => MacroOp::Delete(args(name, value)?),
    "create_macro" => {
      let a: CreateArgs = args(name, value)?;
      check_macro(&a.name, &a.steps).map_err(invalid)?;
      MacroOp::Create(a)
    }
    "run_macro" => {
      let a: RunArgs = args(name, value)?;
      require_text("macro_id", &a.macro_id)?;
      let places = usize::from(a.device_ids.is_some())
        + usize::from(a.sync_group_id.is_some())
        + usize::from(a.all_running);
      if places != 1 {
        return Err(invalid(
          "Give one of device_ids, sync_group_id or all_running.",
        ));
      }
      let modes = usize::from(a.repeat.is_some())
        + usize::from(a.until_stopped)
        + usize::from(a.duration_ms.is_some());
      if modes > 1 {
        return Err(invalid(
          "Give at most one of repeat, until_stopped or duration_ms.",
        ));
      }
      a.options().check().map_err(invalid)?;
      MacroOp::Run(a)
    }
    "stop_macro" => MacroOp::Stop(args(name, value)?),
    "macro_status" => MacroOp::Status(args(name, value)?),
    other => return Err(ParseError::UnknownTool(other.to_string())),
  })
}

fn macro_id() -> Value {
  json!({ "type": "string", "description": "Macro id from list_macros, or the macro's exact name." })
}

fn fraction() -> Value {
  json!({ "type": "number", "minimum": 0, "maximum": 1 })
}

fn step_schema() -> Value {
  json!({
    "type": "object",
    "description": "One step. kind picks the action. delayMs is the wait before it. Positions are fractions of the screen, from 0 to 1.",
    "properties": {
      "kind": {
        "type": "string",
        "enum": ["tap", "longPress", "swipe", "scroll", "touch", "key", "text", "wait", "launchApp", "shell", "screenshot"],
      },
      "delayMs": { "type": "integer", "minimum": 0 },
      "x": fraction(),
      "y": fraction(),
      "toX": fraction(),
      "toY": fraction(),
      "holdMs": { "type": "integer", "minimum": 1, "description": "longPress." },
      "durationMs": { "type": "integer", "minimum": 0, "description": "swipe." },
      "phase": { "type": "string", "enum": ["down", "move", "up"], "description": "touch." },
      "finger": { "type": "integer", "minimum": 0, "description": "touch." },
      "key": { "type": "string", "description": "key: HOME, BACK, ENTER, or a KEYCODE_ name or number." },
      "longPress": { "type": "boolean", "description": "key." },
      "times": { "type": "integer", "minimum": 1, "description": "key." },
      "text": { "type": "string", "description": "text." },
      "ms": { "type": "integer", "minimum": 0, "description": "wait." },
      "package": { "type": "string", "description": "launchApp." },
      "command": { "type": "string", "description": "shell." },
    },
    "required": ["kind"],
  })
}

fn id_list(description: &str) -> Value {
  json!({ "type": "array", "items": { "type": "string" }, "description": description })
}

pub fn tools() -> Vec<Tool> {
  vec![
    Tool {
      name: "list_macros",
      title: "List macros",
      description: "List the saved macros: id, name, shortcut and number of steps.",
      effect: Effect::ReadOnly,
      idempotent: true,
      input_schema: object(json!({}), &[]),
    },
    Tool {
      name: "get_macro",
      title: "Get macro",
      description: "One macro with all its steps.",
      effect: Effect::ReadOnly,
      idempotent: true,
      input_schema: object(json!({ "macro_id": macro_id() }), &["macro_id"]),
    },
    Tool {
      name: "create_macro",
      title: "Create macro",
      description: "Save a new macro from steps. Each step waits delayMs, then does its action. Example step: {\"kind\": \"tap\", \"x\": 0.5, \"y\": 0.9, \"delayMs\": 500}.",
      effect: Effect::Write,
      idempotent: false,
      input_schema: object(
        json!({
          "name": { "type": "string", "maxLength": 100 },
          "steps": { "type": "array", "items": step_schema(), "maxItems": MAX_STEPS },
          "shortcut": { "type": "string", "description": "A key combination such as Ctrl+Shift+1 that plays it on the focused device." },
        }),
        &["name", "steps"],
      ),
    },
    Tool {
      name: "delete_macro",
      title: "Delete macro",
      description: "Delete a saved macro.",
      effect: Effect::Destructive,
      idempotent: true,
      input_schema: object(json!({ "macro_id": macro_id() }), &["macro_id"]),
    },
    Tool {
      name: "run_macro",
      title: "Run macro",
      description: "Play a macro on devices, a sync group, or every running device. Give one of device_ids, sync_group_id or all_running. It plays once unless repeat, until_stopped or duration_ms is given. Returns the run at once; call macro_status for progress.",
      effect: Effect::Write,
      idempotent: false,
      input_schema: object(
        json!({
          "macro_id": macro_id(),
          "device_ids": id_list("Device ids or exact display names."),
          "sync_group_id": { "type": "string" },
          "all_running": { "type": "boolean" },
          "repeat": { "type": "integer", "minimum": 1, "maximum": MAX_LOOPS },
          "until_stopped": { "type": "boolean" },
          "duration_ms": { "type": "integer", "minimum": 1, "description": "Start loops until this much time has gone." },
          "speed": { "type": "number", "minimum": MIN_SPEED, "maximum": MAX_SPEED },
          "gap_ms": { "type": "integer", "minimum": 0, "description": "Pause between loops." },
        }),
        &["macro_id"],
      ),
    },
    Tool {
      name: "stop_macro",
      title: "Stop macro",
      description: "Stop playback. With run_id, that run. With device_ids, what plays there. With neither, every run.",
      effect: Effect::Write,
      idempotent: true,
      input_schema: object(
        json!({
          "run_id": { "type": "string" },
          "device_ids": id_list("Device ids or exact display names."),
        }),
        &[],
      ),
    },
    Tool {
      name: "macro_status",
      title: "Macro status",
      description: "The runs, newest first, with the state, loop and step of each device, and the recordings in progress. With run_id, that run only.",
      effect: Effect::ReadOnly,
      idempotent: true,
      input_schema: object(json!({ "run_id": { "type": "string" } }), &[]),
    },
  ]
}

fn find(key: &str) -> Result<Macro, ApiError> {
  library()
    .find(key)
    .ok_or_else(|| ApiError::not_found(format!("There is no macro {key:?}.")))
}

fn device_ids(app: &AppHandle, keys: &[String]) -> Result<Vec<String>, ApiError> {
  keys.iter().map(|key| Ok(device(app, key)?.id)).collect()
}

pub async fn run(app: &AppHandle, op: MacroOp) -> Result<Outcome, ApiError> {
  match op {
    MacroOp::List => to_json(
      library()
        .list()
        .into_iter()
        .map(|m| {
          json!({
            "id": m.id,
            "name": m.name,
            "shortcut": m.shortcut,
            "steps": m.steps.len(),
            "updatedAt": m.updated_at,
          })
        })
        .collect::<Vec<_>>(),
    ),
    MacroOp::Get(a) => to_json(find(&a.macro_id)?),
    MacroOp::Create(a) => {
      let saved = library()
        .save(
          Draft {
            id: None,
            name: a.name,
            steps: a.steps,
            shortcut: a.shortcut,
          },
          &chrono::Utc::now().to_rfc3339(),
        )
        .map_err(ApiError::conflict)?;
      on_device::emit_library(app);
      to_json(saved)
    }
    MacroOp::Delete(a) => {
      let item = find(&a.macro_id)?;
      library().delete(&item.id).map_err(ApiError::failed)?;
      on_device::emit_library(app);
      to_json(json!({ "deleted": item.id }))
    }
    MacroOp::Run(a) => {
      let item = find(&a.macro_id)?;
      let place = match (&a.device_ids, &a.sync_group_id) {
        (Some(keys), _) => Where::Devices {
          device_ids: device_ids(app, keys)?,
        },
        (None, Some(group_id)) => Where::SyncGroup {
          group_id: group_id.clone(),
        },
        (None, None) => Where::AllRunning,
      };
      let run = on_device::play(app, &item.id, &place, a.options()).map_err(ApiError::conflict)?;
      to_json(run)
    }
    MacroOp::Stop(a) => {
      let ids = device_ids(app, &a.device_ids.unwrap_or_default())?;
      let stopped = runs().stop(a.run_id.as_deref(), &ids);
      to_json(json!({ "stopped": stopped }))
    }
    MacroOp::Status(a) => match a.run_id {
      Some(id) => to_json(
        runs()
          .get(&id)
          .ok_or_else(|| ApiError::not_found(format!("There is no run {id:?}.")))?,
      ),
      None => to_json(json!({
        "runs": runs().list(),
        "recordings": recorder().list(),
      })),
    },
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
  fn a_run_names_one_place_and_one_repeat() {
    let ok = parse(
      "run_macro",
      json!({"macro_id": "m", "device_ids": ["a", "b"], "repeat": 3, "speed": 2.0}),
    );
    let Ok(MacroOp::Run(run)) = ok else {
      panic!("{ok:?}");
    };
    assert_eq!(run.options().repeat, Repeat::Times { count: 3 });
    assert!(parse("run_macro", json!({"macro_id": "m"})).is_err());
    assert!(
      parse(
        "run_macro",
        json!({"macro_id": "m", "all_running": true, "sync_group_id": "g"})
      )
      .is_err()
    );
    assert!(
      parse(
        "run_macro",
        json!({"macro_id": "m", "all_running": true, "repeat": 2, "until_stopped": true})
      )
      .is_err()
    );
    assert!(
      parse(
        "run_macro",
        json!({"macro_id": "m", "all_running": true, "speed": 9})
      )
      .is_err()
    );
  }

  #[test]
  fn create_checks_the_steps() {
    assert!(
      parse(
        "create_macro",
        json!({"name": "A", "steps": [{"kind": "tap", "x": 0.5, "y": 0.5, "delayMs": 100}]})
      )
      .is_ok()
    );
    assert!(
      parse(
        "create_macro",
        json!({"name": "A", "steps": [{"kind": "tap", "x": 540, "y": 1200}]})
      )
      .is_err()
    );
    assert!(parse("create_macro", json!({"name": " ", "steps": []})).is_err());
  }
}
