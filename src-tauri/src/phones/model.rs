//! What crosses IPC: field for field `src/types/phones.ts`.

use super::values::{Fault, Object};
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Where the internet traffic of a phone goes.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
  tag = "kind",
  rename_all = "snake_case",
  rename_all_fields = "camelCase"
)]
pub enum Route {
  #[default]
  Computer,
  Route {
    route_id: String,
  },
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Phone {
  pub id: String,
  pub name: String,
  pub model_id: String,
  /// Milliseconds since 1970, as every time here.
  pub created_at: i64,
  pub country: String,
  /// What apps read now, with the names of BareAPK.
  pub device: Object,
  pub route: Route,
  pub follows_route: bool,
  pub movement: Option<Movement>,
  /// Paths of `device`, see [`super::values`].
  pub changed: Vec<String>,
  pub live: Vec<String>,
  pub waiting: Vec<String>,
  pub unseen: Vec<String>,
}

/// What a place follows.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Track {
  File {
    file: String,
  },
  Points {
    /// Latitude and longitude.
    points: Vec<[f64; 2]>,
    meters_per_second: f64,
  },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum MovementState {
  Playing,
  Paused,
  Finished,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Movement {
  pub file: Option<String>,
  pub name: Option<String>,
  pub state: MovementState,
  pub speed: f64,
  pub repeat: bool,
  /// Seconds of the track.
  pub elapsed: f64,
  pub total: f64,
  /// Meters.
  pub distance: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MovementAction {
  Play,
  Pause,
  Stop,
}

/// One step of a phone that moves.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Move {
  pub id: String,
  pub place: Value,
  pub movement: Movement,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum FailureKind {
  NotFound,
  Invalid,
  Route,
  DiskSpace,
  InUse,
  Other,
}

/// Why something did not work. Every command of this area rejects with it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Failure {
  pub kind: FailureKind,
  pub message: String,
  /// For [`FailureKind::Invalid`]: the value.
  pub path: Option<String>,
}

impl Failure {
  pub fn new(kind: FailureKind, message: impl Into<String>) -> Self {
    Self {
      kind,
      message: message.into(),
      path: None,
    }
  }

  pub fn other(message: impl Into<String>) -> Self {
    Self::new(FailureKind::Other, message)
  }

  pub fn unknown_phone() -> Self {
    Self::new(
      FailureKind::NotFound,
      "This phone is not in EmuFleet any more.",
    )
  }

  /// A file operation that failed. `doing` completes "Could not ...".
  pub fn io(doing: &str, error: &std::io::Error) -> Self {
    if crate::compat::model::is_disk_full(error) {
      return Self::new(
        FailureKind::DiskSpace,
        "The disk is full. Free some space and try again.",
      );
    }
    Self::other(format!("Could not {doing}: {error}"))
  }
}

impl From<Fault> for Failure {
  fn from(fault: Fault) -> Self {
    Self {
      kind: FailureKind::Invalid,
      message: fault.message,
      path: Some(fault.path),
    }
  }
}

impl From<crate::compat::model::Failure> for Failure {
  fn from(failure: crate::compat::model::Failure) -> Self {
    use crate::compat::model::FailureKind as Kind;
    let kind = match failure.kind {
      Kind::NotFound => FailureKind::NotFound,
      Kind::DiskSpace => FailureKind::DiskSpace,
      Kind::RouteMissing | Kind::Network => FailureKind::Route,
      _ => FailureKind::Other,
    };
    Self::new(kind, failure.message)
  }
}

impl std::fmt::Display for Failure {
  fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    f.write_str(&self.message)
  }
}
