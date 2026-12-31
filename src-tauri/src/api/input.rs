//! Agent tools for touch, swipe, keys and text. Each one calls the command
//! the device screen calls.
//!
//! A point is a fraction of the screen, from 0 to 1 on each axis, so it is
//! the same on a scaled screenshot: `x / width` and `y / height`.

use super::app::{device, target, to_json};
use super::backend::{ApiError, Outcome};
use super::screen_text;
use super::tools::{Effect, ParseError, Tool, args, device_id, invalid, object, require_text};
use crate::commands::{self, TilePoint};
use crate::stream::input::{Fit, Tile};
use serde::Deserialize;
use serde_json::{Value, json};
use tauri::{AppHandle, Manager};

/// The longest press or swipe, in milliseconds.
pub const MAX_GESTURE_MS: u64 = 10_000;
/// The longest text one call types.
pub const MAX_TEXT_CHARS: usize = 2_000;

pub const NAMES: &[&str] = &["tap", "swipe", "type_text", "press_key"];

#[derive(Debug, Clone, PartialEq)]
pub enum InputOp {
  Tap(TapArgs),
  Swipe(SwipeArgs),
  TypeText(TextArgs),
  PressKey(KeyArgs),
}

/// Where a tap goes.
#[derive(Debug, Clone, PartialEq)]
pub enum TapAt {
  Point { x: f64, y: f64 },
  Text(String),
}

#[derive(Debug, Clone, PartialEq)]
pub struct TapArgs {
  pub device_id: String,
  pub at: TapAt,
  /// Hold the touch this long: a long press.
  pub hold_ms: Option<u64>,
}

/// The arguments of `tap` as a client sends them.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawTap {
  device_id: String,
  x: Option<f64>,
  y: Option<f64>,
  text: Option<String>,
  hold_ms: Option<u64>,
}

impl RawTap {
  fn checked(self) -> Result<TapArgs, ParseError> {
    let at = match (self.text, self.x, self.y) {
      (Some(text), None, None) => {
        require_text("text", &text)?;
        TapAt::Text(text)
      }
      (None, Some(x), Some(y)) => {
        fraction("x", x)?;
        fraction("y", y)?;
        TapAt::Point { x, y }
      }
      _ => return Err(invalid("Give text, or x and y.")),
    };
    gesture_ms("hold_ms", self.hold_ms)?;
    Ok(TapArgs {
      device_id: self.device_id,
      at,
      hold_ms: self.hold_ms,
    })
  }
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SwipeArgs {
  pub device_id: String,
  pub from_x: f64,
  pub from_y: f64,
  pub to_x: f64,
  pub to_y: f64,
  #[serde(default)]
  pub duration_ms: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TextArgs {
  pub device_id: String,
  pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct KeyArgs {
  pub device_id: String,
  pub key: String,
  #[serde(default)]
  pub long_press: bool,
}

fn fraction(field: &str, value: f64) -> Result<(), ParseError> {
  if (0.0..=1.0).contains(&value) {
    Ok(())
  } else {
    Err(invalid(format!("{field} must be from 0 to 1.")))
  }
}

fn gesture_ms(field: &str, value: Option<u64>) -> Result<(), ParseError> {
  match value {
    Some(ms) if ms > MAX_GESTURE_MS => Err(invalid(format!(
      "{field} must be at most {MAX_GESTURE_MS}."
    ))),
    _ => Ok(()),
  }
}

pub fn parse(name: &str, value: Value) -> Result<InputOp, ParseError> {
  Ok(match name {
    "tap" => InputOp::Tap(args::<RawTap>(name, value)?.checked()?),
    "swipe" => {
      let a: SwipeArgs = args(name, value)?;
      for (field, value) in [
        ("from_x", a.from_x),
        ("from_y", a.from_y),
        ("to_x", a.to_x),
        ("to_y", a.to_y),
      ] {
        fraction(field, value)?;
      }
      gesture_ms("duration_ms", a.duration_ms)?;
      InputOp::Swipe(a)
    }
    "type_text" => {
      let a: TextArgs = args(name, value)?;
      if a.text.is_empty() {
        return Err(invalid("text must not be empty."));
      }
      if a.text.chars().count() > MAX_TEXT_CHARS {
        return Err(invalid(format!(
          "text is longer than {MAX_TEXT_CHARS} characters."
        )));
      }
      InputOp::TypeText(a)
    }
    "press_key" => {
      let a: KeyArgs = args(name, value)?;
      require_text("key", &a.key)?;
      InputOp::PressKey(a)
    }
    other => return Err(ParseError::UnknownTool(other.to_string())),
  })
}

fn coordinate(description: &str) -> Value {
  json!({ "type": "number", "minimum": 0, "maximum": 1, "description": description })
}

pub fn tools() -> Vec<Tool> {
  vec![
    Tool {
      name: "tap",
      title: "Tap",
      description: "Touch an element by its text, or one point by x and y. With text, the element in the window in front that shows it is tapped, and an error lists the texts that are there. x and y are fractions of the screen width and height, from 0 to 1: x / width and y / height on a screenshot. hold_ms makes a long press.",
      effect: Effect::Write,
      idempotent: false,
      input_schema: object(
        json!({
          "device_id": device_id(),
          "text": { "type": "string", "description": "The text of the element, or a part of it that no other element has. Not with x and y." },
          "x": coordinate("Fraction of the screen width, from the left."),
          "y": coordinate("Fraction of the screen height, from the top."),
          "hold_ms": { "type": "integer", "minimum": 0, "maximum": MAX_GESTURE_MS },
        }),
        &["device_id"],
      ),
    },
    Tool {
      name: "swipe",
      title: "Swipe",
      description: "Drag from one point to another. Points are fractions of the screen, from 0 to 1. A swipe up from y 0.8 to y 0.2 scrolls a list down.",
      effect: Effect::Write,
      idempotent: false,
      input_schema: object(
        json!({
          "device_id": device_id(),
          "from_x": coordinate("Start, fraction of the width."),
          "from_y": coordinate("Start, fraction of the height."),
          "to_x": coordinate("End, fraction of the width."),
          "to_y": coordinate("End, fraction of the height."),
          "duration_ms": { "type": "integer", "minimum": 0, "maximum": MAX_GESTURE_MS },
        }),
        &["device_id", "from_x", "from_y", "to_x", "to_y"],
      ),
    },
    Tool {
      name: "type_text",
      title: "Type text",
      description: "Type text into the field that has focus. Tap the field first.",
      effect: Effect::Write,
      idempotent: false,
      input_schema: object(
        json!({
          "device_id": device_id(),
          "text": { "type": "string", "maxLength": MAX_TEXT_CHARS },
        }),
        &["device_id", "text"],
      ),
    },
    Tool {
      name: "press_key",
      title: "Press key",
      description: "Press one Android key: HOME, BACK, ENTER, APP_SWITCH, VOLUME_UP, POWER, DEL, or any KEYCODE_ name or number.",
      effect: Effect::Write,
      idempotent: false,
      input_schema: object(
        json!({
          "device_id": device_id(),
          "key": { "type": "string", "description": "Key name such as HOME or KEYCODE_BACK, or a keycode number." },
          "long_press": { "type": "boolean" },
        }),
        &["device_id", "key"],
      ),
    },
  ]
}

/// A point on the screen as the input commands take it: a 1 by 1 tile the
/// screen fills.
fn point(x: f64, y: f64) -> TilePoint {
  TilePoint {
    tile: Tile {
      width: 1.0,
      height: 1.0,
    },
    x,
    y,
    fit: Fit::Fill,
  }
}

pub async fn run(app: &AppHandle, op: InputOp) -> Result<Outcome, ApiError> {
  let outcome = match op {
    InputOp::Tap(a) => {
      let id = device(app, &a.device_id)?.id;
      let at = match &a.at {
        TapAt::Point { x, y } => point(*x, *y),
        TapAt::Text(text) => {
          let (adb, serial) = target(app, &id).await?;
          let (x, y) = screen_text::find(&adb, &serial, text).await?;
          let screen = commands::screen_size(&id, &app.state())
            .await
            .map_err(ApiError::from_command)?;
          TilePoint {
            tile: Tile {
              width: f64::from(screen.width),
              height: f64::from(screen.height),
            },
            x,
            y,
            fit: Fit::Fill,
          }
        }
      };
      commands::send_touch(id, at, a.hold_ms, None, app.state()).await
    }
    InputOp::Swipe(a) => {
      let id = device(app, &a.device_id)?.id;
      commands::send_swipe(
        id,
        point(a.from_x, a.from_y),
        point(a.to_x, a.to_y),
        a.duration_ms,
        None,
        app.state(),
      )
      .await
    }
    InputOp::TypeText(a) => {
      let id = device(app, &a.device_id)?.id;
      commands::send_text(id, a.text, None, app.state()).await
    }
    InputOp::PressKey(a) => {
      let id = device(app, &a.device_id)?.id;
      commands::send_key(id, a.key, Some(a.long_press), None, None, app.state()).await
    }
  };
  to_json(outcome.map_err(ApiError::from_command)?)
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
  fn points_are_fractions_and_gestures_are_bounded() {
    assert!(parse("tap", json!({"device_id": "d", "x": 0.5, "y": 1.0})).is_ok());
    assert!(parse("tap", json!({"device_id": "d", "x": 540, "y": 1200})).is_err());
    assert!(
      parse(
        "tap",
        json!({"device_id": "d", "x": 0.5, "y": 0.5, "hold_ms": 60_000})
      )
      .is_err()
    );
    let swipe = json!({"device_id": "d", "from_x": 0.5, "from_y": 0.8, "to_x": 0.5, "to_y": -0.1});
    assert!(parse("swipe", swipe).is_err());
    assert!(parse("type_text", json!({"device_id": "d", "text": ""})).is_err());
    assert!(parse("press_key", json!({"device_id": "d", "key": " "})).is_err());
    assert_eq!(
      parse("press_key", json!({"device_id": "d", "key": "HOME"})),
      Ok(InputOp::PressKey(KeyArgs {
        device_id: "d".into(),
        key: "HOME".into(),
        long_press: false,
      }))
    );
  }

  #[test]
  fn a_tap_has_a_text_or_a_point() {
    let Ok(InputOp::Tap(tap)) = parse("tap", json!({"device_id": "d", "text": "Save"})) else {
      panic!("a text is enough");
    };
    assert_eq!(tap.at, TapAt::Text("Save".into()));
    for wrong in [
      json!({"device_id": "d"}),
      json!({"device_id": "d", "x": 0.5}),
      json!({"device_id": "d", "text": " "}),
      json!({"device_id": "d", "text": "Save", "x": 0.5, "y": 0.5}),
    ] {
      assert!(parse("tap", wrong.clone()).is_err(), "{wrong}");
    }
  }

  #[test]
  fn a_point_fills_a_unit_tile() {
    let p = point(0.25, 0.75);
    assert_eq!(
      (p.tile.width, p.tile.height, p.x, p.y),
      (1.0, 1.0, 0.25, 0.75)
    );
    assert_eq!(p.fit, Fit::Fill);
  }
}
