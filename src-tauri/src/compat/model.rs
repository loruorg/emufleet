//! What crosses IPC: field for field `src/types/compat.ts`.

use serde::{Deserialize, Serialize};
use std::io;
use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum AppState {
  Stopped,
  Starting,
  Running,
  Closing,
}

/// Where an app opens.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
  tag = "kind",
  rename_all = "snake_case",
  rename_all_fields = "camelCase"
)]
pub enum Target {
  #[default]
  Computer,
  Device {
    device_id: String,
  },
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
  tag = "kind",
  rename_all = "snake_case",
  rename_all_fields = "camelCase"
)]
pub enum Network {
  #[default]
  Computer,
  Off,
  Route {
    route_id: String,
  },
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Theme {
  #[default]
  System,
  Light,
  Dark,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Options {
  pub target: Target,
  /// A folder of this computer. The app sees it as `/sdcard/Computer`.
  pub folder: Option<String>,
  pub theme: Theme,
  pub sound: bool,
  pub notifications: bool,
  pub microphone: bool,
  pub network: Network,
  /// Let adb connect to the app, and with it Appium and Android Studio.
  pub adb: bool,
}

impl Default for Options {
  fn default() -> Self {
    Self {
      target: Target::Computer,
      folder: None,
      theme: Theme::System,
      sound: true,
      notifications: true,
      microphone: false,
      network: Network::Computer,
      adb: false,
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FailureKind {
  SetupNeeded,
  MissingAbi,
  Unsupported,
  NotAnApp,
  Crashed,
  Network,
  DiskSpace,
  Cancelled,
  /// The files of the app are gone.
  NotFound,
  FolderMissing,
  DeviceMissing,
  RouteMissing,
  /// A person has to install a browser for the web pages of the app.
  BrowserMissing,
  Other,
}

/// Why something did not work. Every command of this area rejects with it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Failure {
  pub kind: FailureKind,
  pub message: String,
  /// For [`FailureKind::MissingAbi`]: the type to pass to setup.
  #[serde(default)]
  pub abi: Option<String>,
  /// A stack trace or log lines, for a report.
  #[serde(default)]
  pub detail: Option<String>,
}

impl Failure {
  pub fn new(kind: FailureKind, message: impl Into<String>) -> Self {
    Self {
      kind,
      message: message.into(),
      abi: None,
      detail: None,
    }
  }

  pub fn other(message: impl Into<String>) -> Self {
    Self::new(FailureKind::Other, message)
  }

  pub fn not_found(message: impl Into<String>) -> Self {
    Self::new(FailureKind::NotFound, message)
  }

  pub fn cancelled(message: impl Into<String>) -> Self {
    Self::new(FailureKind::Cancelled, message)
  }

  pub fn unknown_app() -> Self {
    Self::not_found("This app is not in EmuFleet any more.")
  }

  pub fn detail(mut self, detail: impl Into<String>) -> Self {
    let detail = detail.into();
    self.detail = (!detail.trim().is_empty()).then_some(detail);
    self
  }

  /// The connection did not work, so a later try can. An answer that says no
  /// stays the same.
  pub fn is_passing(&self) -> bool {
    let says_no = |detail: &String| {
      ["answered 4", "HTTP 4"]
        .iter()
        .any(|no| detail.contains(no))
    };
    self.kind == FailureKind::Network && !self.detail.as_ref().is_some_and(says_no)
  }

  /// A file operation that failed. `doing` completes "Could not ...".
  pub fn io(doing: &str, path: &Path, error: &io::Error) -> Self {
    if is_disk_full(error) {
      return Self::disk_full().detail(format!("{}: {error}", path.display()));
    }
    Self::other(format!("Could not {doing}: {error}")).detail(path.display().to_string())
  }

  pub fn disk_full() -> Self {
    Self::new(
      FailureKind::DiskSpace,
      "The disk is full. Free some space and try again.",
    )
  }
}

impl std::fmt::Display for Failure {
  fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    f.write_str(&self.message)
  }
}

pub fn is_disk_full(error: &io::Error) -> bool {
  matches!(
    error.kind(),
    io::ErrorKind::StorageFull | io::ErrorKind::QuotaExceeded
  )
}

/// One entry of the library: one app with its own data.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct App {
  pub id: String,
  pub name: String,
  pub package: String,
  pub version: String,
  pub version_code: i64,
  /// A `data:image/png` URL.
  pub icon: Option<String>,
  /// Milliseconds since 1970, as every time here.
  pub added_at: i64,
  pub last_opened_at: Option<i64>,
  pub state: AppState,
  /// What the app needs is still on its way, so it cannot open yet.
  pub setting_up: bool,
  pub options: Options,
  /// Where adb finds the app while it is open. Null when it may not connect.
  pub adb_address: Option<String>,
  /// A changed option waits for the next start.
  pub needs_restart: bool,
  /// The app's files and its data. Null until it was measured.
  pub size_bytes: Option<u64>,
  pub failure: Option<Failure>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
  Added,
  Updated,
  Exists,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Added {
  pub app: App,
  pub outcome: Outcome,
}

/// Something that went wrong while nobody waited for an answer.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Problem {
  /// The entry, when there is one.
  pub app_id: Option<String>,
  /// The name of the app or of the file.
  pub name: String,
  pub failure: Failure,
}

/// The files of one drop, by app.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Plan {
  /// One inner list is one app: its base and its splits, or one archive.
  pub apps: Vec<Vec<String>>,
  /// Files that are no app.
  pub ignored: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Stage {
  Program,
  Download,
  Verify,
  Unpack,
  Prepare,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum Setup {
  #[default]
  Idle,
  Running {
    stage: Stage,
    done: u64,
    total: u64,
    /// Bytes a second, for downloads.
    rate: Option<u64>,
    /// The connection is lost. Setup tries again by itself.
    offline: bool,
  },
  Failed {
    failure: Failure,
  },
  Done,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Status {
  pub ready: bool,
  pub supported: bool,
  pub download_bytes: Option<u64>,
  /// Bytes of the browser that comes along, when this computer has none.
  pub browser_bytes: Option<u64>,
  /// The address of its terms.
  pub browser_terms: Option<String>,
  pub installed_bytes: Option<u64>,
  pub free_bytes: Option<u64>,
  pub abis: Vec<String>,
  pub version: Option<String>,
  pub setup: Setup,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Licence {
  pub id: String,
  pub text: String,
}

#[cfg(test)]
mod tests {
  use super::*;
  use serde_json::json;

  #[test]
  fn the_shapes_are_those_of_the_interface() {
    let options = Options {
      target: Target::Device {
        device_id: "d1".into(),
      },
      network: Network::Route {
        route_id: "r1".into(),
      },
      ..Options::default()
    };
    let value = json!({
      "target": { "kind": "device", "deviceId": "d1" },
      "folder": null,
      "theme": "system",
      "sound": true,
      "notifications": true,
      "microphone": false,
      "network": { "kind": "route", "routeId": "r1" },
      "adb": false,
    });
    assert_eq!(serde_json::to_value(&options).expect("json"), value);
    assert_eq!(
      serde_json::from_value::<Options>(value).expect("options"),
      options
    );
    assert_eq!(
      serde_json::to_value(Setup::Running {
        stage: Stage::Download,
        done: 1,
        total: 2,
        rate: None,
        offline: false,
      })
      .expect("json"),
      json!({ "state": "running", "stage": "download", "done": 1, "total": 2, "rate": null, "offline": false })
    );
    assert_eq!(
      serde_json::to_value(Setup::Idle).expect("json"),
      json!({ "state": "idle" })
    );
    assert_eq!(
      serde_json::to_value(Failure::unknown_app()).expect("json")["kind"],
      "not_found"
    );
  }

  #[test]
  fn a_full_disk_has_its_own_kind() {
    let full = Failure::io(
      "copy the app",
      Path::new("/a"),
      &io::Error::from(io::ErrorKind::StorageFull),
    );
    assert_eq!(full.kind, FailureKind::DiskSpace);
    let other = Failure::io(
      "copy the app",
      Path::new("/a"),
      &io::Error::from(io::ErrorKind::PermissionDenied),
    );
    assert_eq!(other.kind, FailureKind::Other);
    assert_eq!(other.detail.as_deref(), Some("/a"));
  }
}
