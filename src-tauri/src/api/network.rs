//! Agent tools for a device's network: its route state and port forwards.

use super::app::{device, to_json};
use super::backend::{ApiError, Outcome};
use super::tools::{
  DeviceArgs, Effect, ParseError, Tool, args, device_id, device_only, invalid, object,
};
use crate::commands;
use serde::Deserialize;
use serde_json::{Value, json};
use tauri::{AppHandle, Manager};

pub const NAMES: &[&str] = &["get_device_route", "add_port_forward"];

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NetworkOp {
  GetRoute(String),
  AddForward(ForwardArgs),
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ForwardArgs {
  pub device_id: String,
  /// 0 lets the system pick a free port.
  pub host_port: u16,
  pub guest_port: u16,
}

pub fn parse(name: &str, value: Value) -> Result<NetworkOp, ParseError> {
  Ok(match name {
    "get_device_route" => NetworkOp::GetRoute(args::<DeviceArgs>(name, value)?.device_id),
    "add_port_forward" => {
      let a: ForwardArgs = args(name, value)?;
      if a.guest_port == 0 {
        return Err(invalid("guest_port must be from 1 to 65535."));
      }
      NetworkOp::AddForward(a)
    }
    other => return Err(ParseError::UnknownTool(other.to_string())),
  })
}

pub fn tools() -> Vec<Tool> {
  vec![
    Tool {
      name: "get_device_route",
      title: "Get device route",
      description: "What a device's route does now: the route id, its state, what goes through it and what goes direct (tcp, dns, udp), the last error, and the bytes carried.",
      effect: Effect::ReadOnly,
      idempotent: true,
      input_schema: device_only(),
    },
    Tool {
      name: "add_port_forward",
      title: "Add port forward",
      description: "Forward a TCP port on 127.0.0.1 of this computer to a port on the device. host_port 0 picks a free port; the reply names it.",
      effect: Effect::Write,
      idempotent: true,
      input_schema: object(
        json!({
          "device_id": device_id(),
          "host_port": { "type": "integer", "minimum": 0, "maximum": 65535 },
          "guest_port": { "type": "integer", "minimum": 1, "maximum": 65535 },
        }),
        &["device_id", "host_port", "guest_port"],
      ),
    },
  ]
}

pub async fn run(app: &AppHandle, op: NetworkOp) -> Result<Outcome, ApiError> {
  match op {
    NetworkOp::GetRoute(key) => {
      let id = device(app, &key)?.id;
      to_json(crate::egress::service::device_route(&id))
    }
    NetworkOp::AddForward(a) => {
      let id = device(app, &a.device_id)?.id;
      to_json(
        commands::add_forward(id, a.host_port, a.guest_port, app.state())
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
  fn a_guest_port_is_needed() {
    let forward = |guest: u16| {
      parse(
        "add_port_forward",
        json!({"device_id": "d", "host_port": 0, "guest_port": guest}),
      )
    };
    assert!(forward(0).is_err());
    assert!(forward(8080).is_ok());
  }
}
