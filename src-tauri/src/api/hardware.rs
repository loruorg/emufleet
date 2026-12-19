//! Agent tools for the emulated hardware: battery, rotation, sensors and
//! link shaping. Each one calls the command the device screen calls.

use super::app::{device, to_json};
use super::backend::{ApiError, Outcome};
use super::tools::{
  DeviceArgs, Effect, ParseError, Tool, args, device_id, device_only, invalid, object, require_text,
};
use crate::commands;
use crate::console::verb::{BatteryHealth, BatteryStatus};
use crate::widgets::network::{DelaySetting, LinkProfile, NetworkShaping, SpeedSetting};
use crate::widgets::posture::Rotation;
use crate::widgets::power::BatteryPatch;
use serde::Deserialize;
use serde_json::{Value, json};
use tauri::{AppHandle, Manager};

pub const NAMES: &[&str] = &[
  "battery",
  "rotate",
  "list_sensors",
  "set_sensor",
  "set_network",
];

#[derive(Debug, Clone, PartialEq)]
pub enum HardwareOp {
  Battery(BatteryArgs),
  Rotate(RotateArgs),
  ListSensors(String),
  SetSensor(SensorArgs),
  SetNetwork(NetworkArgs),
}

/// With no field, a read of the battery. With any, a change.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BatteryArgs {
  pub device_id: String,
  #[serde(default)]
  pub level: Option<u8>,
  #[serde(default)]
  pub charger: Option<bool>,
  #[serde(default)]
  pub status: Option<BatteryStatus>,
  #[serde(default)]
  pub health: Option<BatteryHealth>,
}

impl BatteryArgs {
  fn patch(&self) -> BatteryPatch {
    BatteryPatch {
      ac_online: self.charger,
      status: self.status,
      health: self.health,
      present: None,
      capacity: self.level,
    }
  }
}

/// With no orientation, a quarter turn. `auto_rotate` turns on auto-rotate in
/// Android first, so the screen follows the device.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RotateArgs {
  pub device_id: String,
  #[serde(default)]
  pub orientation: Option<Rotation>,
  #[serde(default)]
  pub auto_rotate: bool,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SensorArgs {
  pub device_id: String,
  pub name: String,
  pub values: Vec<f64>,
}

/// A link speed: a named profile, or rates in kilobits per second.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(untagged)]
pub enum Speed {
  Profile(LinkProfile),
  Custom { up_kbits: u32, down_kbits: u32 },
}

/// A link delay: a named profile, or a range in milliseconds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(untagged)]
pub enum Delay {
  Profile(LinkProfile),
  Custom { min_ms: u32, max_ms: u32 },
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NetworkArgs {
  pub device_id: String,
  #[serde(default)]
  pub speed: Option<Speed>,
  #[serde(default)]
  pub delay: Option<Delay>,
}

impl NetworkArgs {
  fn shaping(&self) -> NetworkShaping {
    NetworkShaping {
      speed: self.speed.map(|speed| match speed {
        Speed::Profile(profile) => SpeedSetting::Profile { profile },
        Speed::Custom {
          up_kbits,
          down_kbits,
        } => SpeedSetting::Custom {
          up_kbits,
          down_kbits,
        },
      }),
      delay: self.delay.map(|delay| match delay {
        Delay::Profile(profile) => DelaySetting::Profile { profile },
        Delay::Custom { min_ms, max_ms } => DelaySetting::Custom { min_ms, max_ms },
      }),
    }
  }
}

pub fn parse(name: &str, value: Value) -> Result<HardwareOp, ParseError> {
  Ok(match name {
    "battery" => {
      let a: BatteryArgs = args(name, value)?;
      if a.level.is_some_and(|level| level > 100) {
        return Err(invalid("level must be from 0 to 100."));
      }
      HardwareOp::Battery(a)
    }
    "rotate" => HardwareOp::Rotate(args(name, value)?),
    "list_sensors" => HardwareOp::ListSensors(args::<DeviceArgs>(name, value)?.device_id),
    "set_sensor" => {
      let a: SensorArgs = args(name, value)?;
      require_text("name", &a.name)?;
      if a.values.is_empty() || a.values.iter().any(|v| !v.is_finite()) {
        return Err(invalid("values must be one or more finite numbers."));
      }
      HardwareOp::SetSensor(a)
    }
    "set_network" => {
      let a: NetworkArgs = args(name, value)?;
      if a.speed.is_none() && a.delay.is_none() {
        return Err(invalid("Give speed, delay or both."));
      }
      HardwareOp::SetNetwork(a)
    }
    other => return Err(ParseError::UnknownTool(other.to_string())),
  })
}

fn profiles() -> Value {
  json!([
    "gsm",
    "hscsd",
    "gprs",
    "edge",
    "umts",
    "hsdpa",
    "lte",
    "evdo",
    "5g",
    "unlimited"
  ])
}

pub fn tools() -> Vec<Tool> {
  vec![
    Tool {
      name: "battery",
      title: "Battery",
      description: "Read the battery, or change it: level in percent, charger on or off, status and health. With only device_id, nothing changes.",
      effect: Effect::Write,
      idempotent: true,
      input_schema: object(
        json!({
          "device_id": device_id(),
          "level": { "type": "integer", "minimum": 0, "maximum": 100 },
          "charger": { "type": "boolean", "description": "True: on the charger." },
          "status": { "type": "string", "enum": ["unknown", "charging", "discharging", "not-charging", "full"] },
          "health": { "type": "string", "enum": ["unknown", "good", "overheat", "dead", "overvoltage", "failure"] },
        }),
        &["device_id"],
      ),
    },
    Tool {
      name: "rotate",
      title: "Rotate",
      description: "Turn the device to an orientation, or a quarter turn when none is given. The reply gives the sensor rotation and, in screen, what Android shows: kind follows, held (with shows and reason autoRotateOff or locked) or unread. Set auto_rotate to turn on auto-rotate in Android first.",
      effect: Effect::Write,
      idempotent: false,
      input_schema: object(
        json!({
          "device_id": device_id(),
          "orientation": {
            "type": "string",
            "enum": ["portrait", "landscape", "reversePortrait", "reverseLandscape"],
          },
          "auto_rotate": { "type": "boolean", "description": "True: turn on auto-rotate in Android first, so the screen turns with the device." },
        }),
        &["device_id"],
      ),
    },
    Tool {
      name: "list_sensors",
      title: "List sensors",
      description: "List the device's sensors with their current values.",
      effect: Effect::ReadOnly,
      idempotent: true,
      input_schema: device_only(),
    },
    Tool {
      name: "set_sensor",
      title: "Set sensor",
      description: "Set one sensor's values, such as acceleration x y z in m/s². Names come from list_sensors.",
      effect: Effect::Write,
      idempotent: true,
      input_schema: object(
        json!({
          "device_id": device_id(),
          "name": { "type": "string", "description": "Sensor name from list_sensors, such as acceleration." },
          "values": { "type": "array", "items": { "type": "number" }, "minItems": 1 },
        }),
        &["device_id", "name", "values"],
      ),
    },
    Tool {
      name: "set_network",
      title: "Set network",
      description: "Shape the device's cellular link: speed and delay, each a profile name or exact values.",
      effect: Effect::Write,
      idempotent: true,
      input_schema: object(
        json!({
          "device_id": device_id(),
          "speed": { "oneOf": [
            { "type": "string", "enum": profiles() },
            {
              "type": "object",
              "properties": { "up_kbits": { "type": "integer", "minimum": 0 }, "down_kbits": { "type": "integer", "minimum": 0 } },
              "required": ["up_kbits", "down_kbits"],
              "additionalProperties": false,
            },
          ] },
          "delay": { "oneOf": [
            { "type": "string", "enum": profiles() },
            {
              "type": "object",
              "properties": { "min_ms": { "type": "integer", "minimum": 0 }, "max_ms": { "type": "integer", "minimum": 0 } },
              "required": ["min_ms", "max_ms"],
              "additionalProperties": false,
            },
          ] },
        }),
        &["device_id"],
      ),
    },
  ]
}

pub async fn run(app: &AppHandle, op: HardwareOp) -> Result<Outcome, ApiError> {
  match op {
    HardwareOp::Battery(a) => {
      let id = device(app, &a.device_id)?.id;
      let patch = a.patch();
      let state = if patch.is_empty() {
        commands::get_battery(id, app.state()).await
      } else {
        commands::set_battery(id, patch, app.state()).await
      };
      to_json(state.map_err(ApiError::from_command)?)
    }
    HardwareOp::Rotate(a) => {
      let id = device(app, &a.device_id)?.id;
      if a.auto_rotate {
        commands::enable_auto_rotate(id.clone(), app.state())
          .await
          .map_err(ApiError::from_command)?;
      }
      let state = match a.orientation {
        Some(rotation) => commands::set_orientation(id, rotation, app.state()).await,
        None => commands::rotate_device(id, app.state()).await,
      };
      to_json(state.map_err(ApiError::from_command)?)
    }
    HardwareOp::ListSensors(key) => {
      let id = device(app, &key)?.id;
      to_json(
        commands::list_sensors(id, app.state())
          .await
          .map_err(ApiError::from_command)?,
      )
    }
    HardwareOp::SetSensor(a) => {
      let id = device(app, &a.device_id)?.id;
      to_json(
        commands::set_sensor(id, a.name, a.values, app.state())
          .await
          .map_err(ApiError::from_command)?,
      )
    }
    HardwareOp::SetNetwork(a) => {
      let id = device(app, &a.device_id)?.id;
      to_json(
        commands::set_network_profile(id, a.shaping(), app.state())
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
  fn battery_with_no_field_is_a_read() {
    let Ok(HardwareOp::Battery(read)) = parse("battery", json!({"device_id": "d"})) else {
      panic!("parse");
    };
    assert!(read.patch().is_empty());
    let Ok(HardwareOp::Battery(change)) = parse(
      "battery",
      json!({"device_id": "d", "level": 15, "status": "not-charging"}),
    ) else {
      panic!("parse");
    };
    assert_eq!(change.patch().capacity, Some(15));
    assert_eq!(change.patch().status, Some(BatteryStatus::NotCharging));
    assert!(parse("battery", json!({"device_id": "d", "level": 101})).is_err());
  }

  #[test]
  fn network_takes_profiles_or_exact_values() {
    let Ok(HardwareOp::SetNetwork(a)) = parse(
      "set_network",
      json!({"device_id": "d", "speed": "lte", "delay": {"min_ms": 50, "max_ms": 200}}),
    ) else {
      panic!("parse");
    };
    assert_eq!(
      a.shaping(),
      NetworkShaping {
        speed: Some(SpeedSetting::Profile {
          profile: LinkProfile::Lte
        }),
        delay: Some(DelaySetting::Custom {
          min_ms: 50,
          max_ms: 200
        }),
      }
    );
    assert!(parse("set_network", json!({"device_id": "d"})).is_err());
    assert!(parse("set_network", json!({"device_id": "d", "speed": "wifi"})).is_err());
  }

  #[test]
  fn sensors_need_finite_values() {
    assert!(
      parse(
        "set_sensor",
        json!({"device_id": "d", "name": "acceleration", "values": []})
      )
      .is_err()
    );
    assert!(
      parse(
        "set_sensor",
        json!({"device_id": "d", "name": "acceleration", "values": [0.0, 9.8, 0.0]})
      )
      .is_ok()
    );
    assert!(
      parse(
        "rotate",
        json!({"device_id": "d", "orientation": "reverseLandscape"})
      )
      .is_ok()
    );
  }

  #[test]
  fn rotate_turns_on_auto_rotate_only_when_asked() {
    let Ok(HardwareOp::Rotate(plain)) = parse("rotate", json!({"device_id": "d"})) else {
      panic!("parse");
    };
    assert!(!plain.auto_rotate);
    let Ok(HardwareOp::Rotate(asked)) =
      parse("rotate", json!({"device_id": "d", "auto_rotate": true}))
    else {
      panic!("parse");
    };
    assert!(asked.auto_rotate);
  }
}
