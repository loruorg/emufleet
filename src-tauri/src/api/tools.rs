//! The operations the API offers, once, for both REST and MCP.
//!
//! Each operation is a tool: a name, a JSON Schema for its arguments, and
//! annotations. An MCP `tools/call` names a tool directly. A REST route names
//! one too, and passes its path parameters and body as the arguments. Both
//! then go through [`parse`], so the two surfaces cannot drift apart.

use super::apps::{self, AppsOp};
use super::compat::{self, CompatOp};
use super::extras::{self, ExtrasOp};
use super::folder::{self, FolderArgs};
use super::hardware::{self, HardwareOp};
use super::image;
use super::input::{self, InputOp};
use super::lifecycle::{self, LifecycleOp};
use super::macros::{self, MacroOp};
use super::network::{self, NetworkOp};
use crate::egress::model::ProxyProtocol;
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use std::fmt;
use std::sync::LazyLock;

/// Shell deadline when the caller names none, in seconds.
pub const SHELL_DEFAULT_TIMEOUT_SECS: u64 = 30;
/// Longest shell deadline a caller may ask for, in seconds.
pub const SHELL_MAX_TIMEOUT_SECS: u64 = 120;
/// Longest shell command line accepted, in bytes.
pub const SHELL_MAX_COMMAND_BYTES: usize = 8 * 1024;
/// stdout and stderr are each cut to this many bytes in a reply.
pub const SHELL_OUTPUT_CAP_BYTES: usize = 64 * 1024;
/// Lines a logcat tail returns when the caller names no count.
pub const LOGCAT_DEFAULT_LINES: u32 = 200;
/// Most lines a logcat tail may ask for.
pub const LOGCAT_MAX_LINES: u32 = 5000;
/// A logcat tail is cut to its last this-many bytes.
pub const LOGCAT_OUTPUT_CAP_BYTES: usize = 512 * 1024;

/// One call, parsed and validated.
#[derive(Debug, Clone, PartialEq)]
pub enum Op {
  ListDevices,
  GetDevice(DeviceArgs),
  StartDevice(StartArgs),
  StopDevice(DeviceArgs),
  RestartDevice(DeviceArgs),
  OpenWindow(WindowArgs),
  CreateDevice(CreateArgs),
  DeleteDevice(DeviceArgs),
  ListImages,
  ListProfiles(ProfilesArgs),
  Screenshot(ScreenshotArgs),
  Shell(ShellArgs),
  InstallApk(InstallArgs),
  SetLocation(LocationArgs),
  ListSnapshots(DeviceArgs),
  SaveSnapshot(SnapshotArgs),
  LoadSnapshot(SnapshotArgs),
  LogcatTail(LogcatArgs),
  ListRoutes,
  AddProxy(AddProxyArgs),
  ImportRoutes(ImportArgs),
  CheckRoute(RouteArgs),
  AssignRoute(AssignArgs),
  DeleteRoute(RouteArgs),
  Input(InputOp),
  Apps(AppsOp),
  Hardware(HardwareOp),
  Network(NetworkOp),
  Lifecycle(LifecycleOp),
  Macros(MacroOp),
  Extras(ExtrasOp),
  Folder(FolderArgs),
  Compat(CompatOp),
  /// `GET /v1/setup` and `POST /v1/setup`: for the command line, before
  /// there is a device for a tool to work on.
  SetupState,
  StartSetup(SetupArgs),
  /// `POST /v1/api/off`: works also where a second start of the app cannot
  /// reach the first, such as a machine without a session bus.
  ApiOff,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SetupArgs {
  /// The user accepted Google's Android SDK license.
  #[serde(default)]
  pub accept_licenses: bool,
  /// A system image package. The newest stable one when there is none.
  #[serde(default)]
  pub image: Option<String>,
}

/// For tools that take no arguments: anything but `{}` or nothing is refused.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct NoArgs {}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DeviceArgs {
  pub device_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StartArgs {
  pub device_id: String,
  /// Without Google's emulator window, as the app itself starts a device.
  #[serde(default = "no_emulator_window")]
  pub headless: bool,
}

fn no_emulator_window() -> bool {
  true
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WindowArgs {
  /// The device to show. `None` opens the fleet window.
  #[serde(default)]
  pub device_id: Option<String>,
  #[serde(default)]
  pub start: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CreateArgs {
  pub profile_id: String,
  /// An installed system image package id, as `list_images` reports it.
  pub image: String,
  #[serde(default)]
  pub name: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProfilesArgs {
  #[serde(default)]
  pub query: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ScreenshotArgs {
  pub device_id: String,
  /// Also write the PNG into this host folder.
  #[serde(default)]
  pub save_to_directory: Option<String>,
  /// Scale the reply down to this width, in proportion.
  #[serde(default)]
  pub max_width: Option<u32>,
  #[serde(default)]
  pub format: image::Format,
  /// JPEG quality, from 1 to 100.
  #[serde(default)]
  pub quality: Option<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ShellArgs {
  pub device_id: String,
  pub command: String,
  #[serde(default)]
  pub timeout_seconds: Option<u64>,
}

impl ShellArgs {
  pub fn timeout_secs(&self) -> u64 {
    self.timeout_seconds.unwrap_or(SHELL_DEFAULT_TIMEOUT_SECS)
  }
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct InstallArgs {
  pub device_id: String,
  /// Absolute host path of an APK, split set or bundle.
  pub path: String,
  #[serde(default)]
  pub reinstall: bool,
  #[serde(default)]
  pub grant_permissions: bool,
  #[serde(default)]
  pub allow_test: bool,
  #[serde(default)]
  pub allow_downgrade: bool,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LocationArgs {
  pub device_id: String,
  pub latitude: f64,
  pub longitude: f64,
  #[serde(default)]
  pub altitude: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SnapshotArgs {
  pub device_id: String,
  pub name: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LogcatArgs {
  pub device_id: String,
  #[serde(default)]
  pub lines: Option<u32>,
}

impl LogcatArgs {
  pub fn line_count(&self) -> u32 {
    self.lines.unwrap_or(LOGCAT_DEFAULT_LINES)
  }
}

/// A proxy from a link, or from fields. The backend refuses a call with
/// neither.
#[derive(Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AddProxyArgs {
  #[serde(default)]
  pub link: Option<String>,
  #[serde(default)]
  pub protocol: Option<ProxyProtocol>,
  #[serde(default)]
  pub host: Option<String>,
  #[serde(default)]
  pub port: Option<u16>,
  #[serde(default)]
  pub username: Option<String>,
  #[serde(default)]
  pub password: Option<String>,
  #[serde(default)]
  pub cipher: Option<String>,
  #[serde(default)]
  pub name: Option<String>,
  #[serde(default)]
  pub tags: Option<Vec<String>>,
}

impl fmt::Debug for AddProxyArgs {
  /// No password or share link in a log line.
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    f.debug_struct("AddProxyArgs")
      .field("link", &self.link.as_ref().map(|_| "…"))
      .field("protocol", &self.protocol)
      .field("host", &self.host)
      .field("port", &self.port)
      .field("username", &self.username)
      .field("password", &self.password.as_ref().map(|_| "…"))
      .field("name", &self.name)
      .finish()
  }
}

#[derive(Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ImportArgs {
  /// Proxy lines, share links, a JSON export or WireGuard text.
  pub text: String,
  #[serde(default)]
  pub default_protocol: Option<ProxyProtocol>,
}

impl fmt::Debug for ImportArgs {
  /// The text can hold passwords and keys, so only its size is shown.
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    f.debug_struct("ImportArgs")
      .field("text_bytes", &self.text.len())
      .field("default_protocol", &self.default_protocol)
      .finish()
  }
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RouteArgs {
  pub route_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AssignArgs {
  pub device_id: String,
  /// `None`, or no field, sends the device direct.
  #[serde(default)]
  pub route_id: Option<String>,
}

/// Longest import text accepted, in bytes.
pub const IMPORT_MAX_BYTES: usize = 512 * 1024;

/// Why a call could not be turned into an [`Op`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ParseError {
  UnknownTool(String),
  Invalid(String),
}

impl std::fmt::Display for ParseError {
  fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    match self {
      Self::UnknownTool(name) => write!(f, "Unknown tool: {name}"),
      Self::Invalid(message) => f.write_str(message),
    }
  }
}

pub(super) fn args<T: DeserializeOwned>(tool: &str, value: Value) -> Result<T, ParseError> {
  let value = if value.is_null() { json!({}) } else { value };
  serde_json::from_value(value)
    .map_err(|e| ParseError::Invalid(format!("Invalid arguments for {tool}: {e}")))
}

pub(super) fn invalid(message: impl Into<String>) -> ParseError {
  ParseError::Invalid(message.into())
}

pub(super) fn require_text(field: &str, value: &str) -> Result<(), ParseError> {
  if value.trim().is_empty() {
    return Err(invalid(format!("{field} must not be empty.")));
  }
  Ok(())
}

pub(super) fn require_absolute(field: &str, value: &str) -> Result<(), ParseError> {
  require_text(field, value)?;
  if !std::path::Path::new(value).is_absolute() {
    return Err(invalid(format!(
      "{field} must be an absolute path on this computer."
    )));
  }
  Ok(())
}

/// Turn a tool name and its JSON arguments into a validated [`Op`].
pub fn parse(name: &str, value: Value) -> Result<Op, ParseError> {
  let op = match name {
    "list_devices" => {
      args::<NoArgs>(name, value)?;
      Op::ListDevices
    }
    "get_device" => Op::GetDevice(args(name, value)?),
    "start_device" => Op::StartDevice(args(name, value)?),
    "stop_device" => Op::StopDevice(args(name, value)?),
    "restart_device" => Op::RestartDevice(args(name, value)?),
    "open_window" => Op::OpenWindow(args(name, value)?),
    "create_device" => {
      let a: CreateArgs = args(name, value)?;
      require_text("profile_id", &a.profile_id)?;
      require_text("image", &a.image)?;
      Op::CreateDevice(a)
    }
    "delete_device" => Op::DeleteDevice(args(name, value)?),
    "list_images" => {
      args::<NoArgs>(name, value)?;
      Op::ListImages
    }
    "list_device_profiles" => Op::ListProfiles(args(name, value)?),
    "screenshot" => {
      let a: ScreenshotArgs = args(name, value)?;
      if let Some(dir) = &a.save_to_directory {
        require_absolute("save_to_directory", dir)?;
      }
      if a.max_width.is_some_and(|width| width < image::MIN_WIDTH) {
        return Err(invalid(format!(
          "max_width must be {} or more.",
          image::MIN_WIDTH
        )));
      }
      if a
        .quality
        .is_some_and(|quality| !(1..=100).contains(&quality))
      {
        return Err(invalid("quality must be from 1 to 100."));
      }
      Op::Screenshot(a)
    }
    "shell" => {
      let a: ShellArgs = args(name, value)?;
      require_text("command", &a.command)?;
      if a.command.len() > SHELL_MAX_COMMAND_BYTES {
        return Err(invalid(format!(
          "command is longer than {SHELL_MAX_COMMAND_BYTES} bytes."
        )));
      }
      if !(1..=SHELL_MAX_TIMEOUT_SECS).contains(&a.timeout_secs()) {
        return Err(invalid(format!(
          "timeout_seconds must be from 1 to {SHELL_MAX_TIMEOUT_SECS}."
        )));
      }
      Op::Shell(a)
    }
    "install_apk" => {
      let a: InstallArgs = args(name, value)?;
      require_absolute("path", &a.path)?;
      Op::InstallApk(a)
    }
    "set_location" => {
      let a: LocationArgs = args(name, value)?;
      if !(-90.0..=90.0).contains(&a.latitude) {
        return Err(invalid("latitude must be from -90 to 90."));
      }
      if !(-180.0..=180.0).contains(&a.longitude) {
        return Err(invalid("longitude must be from -180 to 180."));
      }
      if a.altitude.is_some_and(|alt| !alt.is_finite()) {
        return Err(invalid("altitude must be a finite number."));
      }
      Op::SetLocation(a)
    }
    "list_snapshots" => Op::ListSnapshots(args(name, value)?),
    "save_snapshot" | "load_snapshot" => {
      let a: SnapshotArgs = args(name, value)?;
      require_text("name", &a.name)?;
      if name == "save_snapshot" {
        Op::SaveSnapshot(a)
      } else {
        Op::LoadSnapshot(a)
      }
    }
    "logcat_tail" => {
      let a: LogcatArgs = args(name, value)?;
      if !(1..=LOGCAT_MAX_LINES).contains(&a.line_count()) {
        return Err(invalid(format!(
          "lines must be from 1 to {LOGCAT_MAX_LINES}."
        )));
      }
      Op::LogcatTail(a)
    }
    "list_routes" => {
      args::<NoArgs>(name, value)?;
      Op::ListRoutes
    }
    "add_proxy" => Op::AddProxy(args(name, value)?),
    "import_routes" => {
      let a: ImportArgs = args(name, value)?;
      require_text("text", &a.text)?;
      if a.text.len() > IMPORT_MAX_BYTES {
        return Err(invalid(format!(
          "text is longer than {IMPORT_MAX_BYTES} bytes."
        )));
      }
      Op::ImportRoutes(a)
    }
    "check_route" | "delete_route" => {
      let a: RouteArgs = args(name, value)?;
      require_text("route_id", &a.route_id)?;
      if name == "check_route" {
        Op::CheckRoute(a)
      } else {
        Op::DeleteRoute(a)
      }
    }
    "assign_route" => Op::AssignRoute(args(name, value)?),
    other if input::NAMES.contains(&other) => Op::Input(input::parse(other, value)?),
    other if apps::NAMES.contains(&other) => Op::Apps(apps::parse(other, value)?),
    other if hardware::NAMES.contains(&other) => Op::Hardware(hardware::parse(other, value)?),
    other if network::NAMES.contains(&other) => Op::Network(network::parse(other, value)?),
    other if lifecycle::NAMES.contains(&other) => Op::Lifecycle(lifecycle::parse(other, value)?),
    other if macros::NAMES.contains(&other) => Op::Macros(macros::parse(other, value)?),
    other if extras::NAMES.contains(&other) => Op::Extras(extras::parse(other, value)?),
    other if folder::NAMES.contains(&other) => Op::Folder(folder::parse(other, value)?),
    other if compat::NAMES.contains(&other) => Op::Compat(compat::parse(other, value)?),
    other => return Err(ParseError::UnknownTool(other.to_string())),
  };
  Ok(op)
}

/// What a tool does to the machine, for the MCP annotations.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Effect {
  ReadOnly,
  Write,
  Destructive,
}

/// One entry of `tools/list`.
#[derive(Debug, Clone)]
pub struct Tool {
  pub name: &'static str,
  pub title: &'static str,
  pub description: &'static str,
  pub effect: Effect,
  pub idempotent: bool,
  pub input_schema: Value,
}

impl Tool {
  /// The `tools/list` shape.
  pub fn to_json(&self) -> Value {
    json!({
      "name": self.name,
      "title": self.title,
      "description": self.description,
      "inputSchema": self.input_schema,
      "annotations": {
        "title": self.title,
        "readOnlyHint": self.effect == Effect::ReadOnly,
        "destructiveHint": self.effect == Effect::Destructive,
        "idempotentHint": self.idempotent,
        "openWorldHint": false,
      },
    })
  }
}

pub(super) fn device_id() -> Value {
  json!({
    "type": "string",
    "description": "Device id from list_devices, or the device's exact display name."
  })
}

pub(super) fn object(properties: Value, required: &[&str]) -> Value {
  json!({
    "type": "object",
    "properties": properties,
    "required": required,
    "additionalProperties": false,
  })
}

pub(super) fn device_only() -> Value {
  object(json!({ "device_id": device_id() }), &["device_id"])
}

fn route_id() -> Value {
  json!({ "type": "string", "description": "Route id from list_routes." })
}

fn protocol() -> Value {
  json!({
    "type": "string",
    "enum": ["http", "https", "socks4", "socks5", "shadowsocks", "vless", "vmess", "trojan"],
  })
}

fn snapshot_name() -> Value {
  object(
    json!({
      "device_id": device_id(),
      "name": { "type": "string", "description": "Snapshot name." },
    }),
    &["device_id", "name"],
  )
}

/// Every tool, in the order `tools/list` returns them.
pub static TOOLS: LazyLock<Vec<Tool>> = LazyLock::new(|| {
  use Effect::{Destructive, ReadOnly, Write};
  vec![
    Tool {
      name: "list_devices",
      title: "List devices",
      description: "List every emulator EmuFleet manages, with its id, name, status, API level and console port.",
      effect: ReadOnly,
      idempotent: true,
      input_schema: object(json!({}), &[]),
    },
    Tool {
      name: "get_device",
      title: "Get device",
      description: "Get one device record.",
      effect: ReadOnly,
      idempotent: true,
      input_schema: device_only(),
    },
    Tool {
      name: "start_device",
      title: "Start device",
      description: "Start a device. One that runs or boots already stays as it is. Returns when the emulator process is launched; the device then boots, which takes from seconds to minutes. Call wait_for_boot next. No window opens: open_window shows the device on this computer.",
      effect: Write,
      idempotent: true,
      input_schema: object(
        json!({
          "device_id": device_id(),
          "headless": { "type": "boolean", "description": "Run without Google's emulator window. Default true." },
        }),
        &["device_id"],
      ),
    },
    Tool {
      name: "stop_device",
      title: "Stop device",
      description: "Stop a running device.",
      effect: Write,
      idempotent: true,
      input_schema: device_only(),
    },
    Tool {
      name: "restart_device",
      title: "Restart device",
      description: "Restart the Android system of a running device. The device keeps its record, its live screen and its route. Its status goes to \"booting\", then \"running\". Poll get_device until status is \"running\".",
      effect: Write,
      idempotent: false,
      input_schema: device_only(),
    },
    Tool {
      name: "open_window",
      title: "Open window",
      description: "Show a device in its own EmuFleet window on this computer, or the fleet wall when device_id is not given. A window that is open comes to the front.",
      effect: Write,
      idempotent: true,
      input_schema: object(
        json!({
          "device_id": device_id(),
          "start": { "type": "boolean", "description": "Start the device if it is stopped. Default false." },
        }),
        &[],
      ),
    },
    Tool {
      name: "create_device",
      title: "Create device",
      description: "Create a device from a hardware profile (list_device_profiles) and an installed system image (list_images).",
      effect: Write,
      idempotent: false,
      input_schema: object(
        json!({
          "profile_id": { "type": "string", "description": "Profile id from list_device_profiles." },
          "image": { "type": "string", "description": "Installed image package id from list_images, such as system-images;android-35;google_apis;arm64-v8a." },
          "name": { "type": "string", "description": "Display name. Default: the profile's name." },
        }),
        &["profile_id", "image"],
      ),
    },
    Tool {
      name: "delete_device",
      title: "Delete device",
      description: "Delete a stopped device and all of its data. Cannot be undone.",
      effect: Destructive,
      idempotent: true,
      input_schema: device_only(),
    },
    Tool {
      name: "list_images",
      title: "List system images",
      description: "List the Android system images installed on this computer.",
      effect: ReadOnly,
      idempotent: true,
      input_schema: object(json!({}), &[]),
    },
    Tool {
      name: "list_device_profiles",
      title: "List device profiles",
      description: "List the hardware profiles a device can be created from.",
      effect: ReadOnly,
      idempotent: true,
      input_schema: object(
        json!({
          "query": { "type": "string", "description": "Keep only profiles whose id, brand or name contains this text." },
        }),
        &[],
      ),
    },
    Tool {
      name: "screenshot",
      title: "Take screenshot",
      description: "Capture the screen of a running device. max_width scales the reply down; format jpeg makes it smaller still.",
      effect: ReadOnly,
      idempotent: true,
      input_schema: object(
        json!({
          "device_id": device_id(),
          "save_to_directory": { "type": "string", "description": "Also save the full-size PNG into this absolute host folder. Never overwrites a file." },
          "max_width": { "type": "integer", "minimum": image::MIN_WIDTH, "description": "Scale the image down to this width, in proportion." },
          "format": { "type": "string", "enum": ["png", "jpeg"], "description": "Default png." },
          "quality": { "type": "integer", "minimum": 1, "maximum": 100, "description": "JPEG quality. Default 80." },
        }),
        &["device_id"],
      ),
    },
    Tool {
      name: "shell",
      title: "Run shell command",
      description: "Run a command with the device's sh (adb shell). Output is cut at 64 KiB per stream.",
      effect: Destructive,
      idempotent: false,
      input_schema: object(
        json!({
          "device_id": device_id(),
          "command": { "type": "string", "description": "Command line for the device's sh, such as: getprop ro.build.version.release" },
          "timeout_seconds": { "type": "integer", "minimum": 1, "maximum": SHELL_MAX_TIMEOUT_SECS, "description": "Deadline. Default 30." },
        }),
        &["device_id", "command"],
      ),
    },
    Tool {
      name: "install_apk",
      title: "Install APK",
      description: "Install an APK, split APK set or app bundle from a path on this computer.",
      effect: Write,
      idempotent: false,
      input_schema: object(
        json!({
          "device_id": device_id(),
          "path": { "type": "string", "description": "Absolute path of the .apk, .apks, .xapk or .apkm file on this computer." },
          "reinstall": { "type": "boolean", "description": "Replace an installed version." },
          "grant_permissions": { "type": "boolean", "description": "Grant every runtime permission." },
          "allow_test": { "type": "boolean", "description": "Allow a test-only (debug) APK." },
          "allow_downgrade": { "type": "boolean", "description": "Allow a lower version code." },
        }),
        &["device_id", "path"],
      ),
    },
    Tool {
      name: "set_location",
      title: "Set GPS location",
      description: "Set the device's GPS position.",
      effect: Write,
      idempotent: true,
      input_schema: object(
        json!({
          "device_id": device_id(),
          "latitude": { "type": "number", "minimum": -90, "maximum": 90 },
          "longitude": { "type": "number", "minimum": -180, "maximum": 180 },
          "altitude": { "type": "number", "description": "Meters." },
        }),
        &["device_id", "latitude", "longitude"],
      ),
    },
    Tool {
      name: "list_snapshots",
      title: "List snapshots",
      description: "List the device's saved snapshots.",
      effect: ReadOnly,
      idempotent: true,
      input_schema: device_only(),
    },
    Tool {
      name: "save_snapshot",
      title: "Save snapshot",
      description: "Save the running device's state as a named snapshot. Replaces a snapshot with the same name.",
      effect: Destructive,
      idempotent: false,
      input_schema: snapshot_name(),
    },
    Tool {
      name: "load_snapshot",
      title: "Load snapshot",
      description: "Restore the running device to a named snapshot. Its current state is lost.",
      effect: Destructive,
      idempotent: false,
      input_schema: snapshot_name(),
    },
    Tool {
      name: "logcat_tail",
      title: "Read logcat",
      description: "Return the last lines of the device's log.",
      effect: ReadOnly,
      idempotent: true,
      input_schema: object(
        json!({
          "device_id": device_id(),
          "lines": { "type": "integer", "minimum": 1, "maximum": LOGCAT_MAX_LINES, "description": "Default 200." },
        }),
        &["device_id"],
      ),
    },
    Tool {
      name: "list_routes",
      title: "List routes",
      description: "List the saved proxies and VPNs, and which device uses which route. Passwords and keys are never returned.",
      effect: ReadOnly,
      idempotent: true,
      input_schema: object(json!({}), &[]),
    },
    Tool {
      name: "add_proxy",
      title: "Add proxy",
      description: "Save a proxy. Give a link (a proxy line or a share link), or protocol, host and port.",
      effect: Write,
      idempotent: false,
      input_schema: object(
        json!({
          "link": { "type": "string", "description": "A line such as host:port:user:pass, or a link such as socks5://user:pass@host:1080, ss://..., vless://..., vmess://... or trojan://...." },
          "protocol": protocol(),
          "host": { "type": "string" },
          "port": { "type": "integer", "minimum": 1, "maximum": 65535 },
          "username": { "type": "string" },
          "password": { "type": "string" },
          "cipher": { "type": "string", "description": "Shadowsocks cipher, such as chacha20-ietf-poly1305." },
          "name": { "type": "string", "description": "Display name. Default: the link name, else host:port." },
          "tags": { "type": "array", "items": { "type": "string" } },
        }),
        &[],
      ),
    },
    Tool {
      name: "import_routes",
      title: "Import routes",
      description: "Save every valid route in a text: proxy lines, share links, a JSON export or WireGuard configs. Routes that are already saved are skipped.",
      effect: Write,
      idempotent: false,
      input_schema: object(
        json!({
          "text": { "type": "string", "description": "One proxy or link per line, a JSON export, or one or more WireGuard .conf texts." },
          "default_protocol": protocol(),
        }),
        &["text"],
      ),
    },
    Tool {
      name: "check_route",
      title: "Check route",
      description: "Send one HTTPS request and one encrypted DNS handshake through a route. Returns the exit address, country, latency and whether encrypted DNS works.",
      effect: Write,
      idempotent: false,
      input_schema: object(json!({ "route_id": route_id() }), &["route_id"]),
    },
    Tool {
      name: "assign_route",
      title: "Assign route",
      description: "Send a device's traffic through a route. A running device changes at once. Leave out route_id, or pass null, to send the device direct.",
      effect: Write,
      idempotent: true,
      input_schema: object(
        json!({
          "device_id": device_id(),
          "route_id": { "type": ["string", "null"], "description": "Route id from list_routes. Null or left out: direct." },
        }),
        &["device_id"],
      ),
    },
    Tool {
      name: "delete_route",
      title: "Delete route",
      description: "Delete a saved route. Refused while a device uses it.",
      effect: Destructive,
      idempotent: true,
      input_schema: object(json!({ "route_id": route_id() }), &["route_id"]),
    },
  ]
  .into_iter()
  .chain(input::tools())
  .chain(apps::tools())
  .chain(hardware::tools())
  .chain(network::tools())
  .chain(lifecycle::tools())
  .chain(macros::tools())
  .chain(extras::tools())
  .chain(folder::tools())
  .chain(compat::tools())
  .collect()
});

pub fn find(name: &str) -> Option<&'static Tool> {
  TOOLS.iter().find(|tool| tool.name == name)
}

#[cfg(test)]
mod tests {
  use super::*;

  /// Google's window beside EmuFleet's own is what a user has to close.
  #[test]
  fn a_start_opens_no_emulator_window_unless_asked() {
    let headless = |value| match parse("start_device", value).expect("a start") {
      Op::StartDevice(start) => start.headless,
      other => panic!("{other:?}"),
    };
    assert!(headless(json!({ "device_id": "d1" })));
    assert!(headless(json!({ "device_id": "d1", "headless": true })));
    assert!(!headless(json!({ "device_id": "d1", "headless": false })));
  }

  #[test]
  fn every_tool_parses_with_its_minimal_arguments() {
    let minimal = |tool: &Tool| -> Value {
      let mut args = serde_json::Map::new();
      for key in tool.input_schema["required"].as_array().expect("required") {
        let key = key.as_str().expect("key");
        let absolute = if cfg!(windows) { "C:\\a.apk" } else { "/a.apk" };
        let value = match key {
          "latitude" | "longitude" => json!(1.5),
          "from_x" | "from_y" | "to_x" | "to_y" => json!(0.5),
          "host_port" | "guest_port" => json!(8080),
          "values" => json!([1.0]),
          "steps" => json!([{ "kind": "tap", "x": 0.5, "y": 0.5 }]),
          "path" | "local_path" => json!(absolute),
          "package" => json!("system-images;android-35;google_apis;x86_64"),
          "url" => json!("https://example.com"),
          "on" => json!(true),
          "paths" => json!([absolute]),
          _ => json!("x"),
        };
        args.insert(key.to_string(), value);
      }
      // One of two optional fields is needed.
      if tool.name == "set_network" {
        args.insert("speed".into(), json!("lte"));
      }
      if tool.name == "set_up_computer_apps" {
        args.insert("accept_license".into(), json!(true));
      }
      if tool.name == "run_macro" {
        args.insert("all_running".into(), json!(true));
      }
      if tool.name == "tap" {
        args.insert("text".into(), json!("Save"));
      }
      Value::Object(args)
    };
    for tool in TOOLS.iter() {
      parse(tool.name, minimal(tool)).unwrap_or_else(|e| panic!("{}: {e}", tool.name));
    }
  }

  #[test]
  fn the_tool_names_are_unique_and_complete() {
    let mut names: Vec<&str> = TOOLS.iter().map(|t| t.name).collect();
    names.sort_unstable();
    names.dedup();
    assert_eq!(names.len(), TOOLS.len());
    assert_eq!(names.len(), 71);
  }

  #[test]
  fn destructive_and_read_only_annotations_are_set() {
    let annotations = |name: &str| find(name).expect(name).to_json()["annotations"].clone();
    for name in ["delete_device", "shell", "delete_route"] {
      assert_eq!(annotations(name)["destructiveHint"], json!(true), "{name}");
      assert_eq!(annotations(name)["readOnlyHint"], json!(false), "{name}");
    }
    for name in [
      "list_devices",
      "get_device",
      "list_images",
      "logcat_tail",
      "list_routes",
    ] {
      assert_eq!(annotations(name)["readOnlyHint"], json!(true), "{name}");
      assert_eq!(annotations(name)["destructiveHint"], json!(false), "{name}");
    }
  }

  #[test]
  fn unknown_tools_and_fields_are_refused() {
    assert_eq!(
      parse("format_disk", json!({})),
      Err(ParseError::UnknownTool("format_disk".into()))
    );
    assert!(matches!(
      parse("get_device", json!({"device_id": "a", "extra": 1})),
      Err(ParseError::Invalid(_))
    ));
    assert!(matches!(
      parse("get_device", json!({})),
      Err(ParseError::Invalid(_))
    ));
    assert!(matches!(
      parse("list_devices", json!({"x": 1})),
      Err(ParseError::Invalid(_))
    ));
    assert_eq!(parse("list_devices", Value::Null), Ok(Op::ListDevices));
  }

  #[test]
  fn ranges_are_enforced() {
    let shell = |timeout: u64| {
      parse(
        "shell",
        json!({"device_id": "a", "command": "ls", "timeout_seconds": timeout}),
      )
    };
    assert!(shell(0).is_err());
    assert!(shell(SHELL_MAX_TIMEOUT_SECS + 1).is_err());
    assert!(shell(SHELL_MAX_TIMEOUT_SECS).is_ok());
    assert!(
      parse(
        "shell",
        json!({"device_id": "a", "command": "x".repeat(SHELL_MAX_COMMAND_BYTES + 1)})
      )
      .is_err()
    );
    assert!(parse("shell", json!({"device_id": "a", "command": "  "})).is_err());

    let location = |lat: f64, lon: f64| {
      parse(
        "set_location",
        json!({"device_id": "a", "latitude": lat, "longitude": lon}),
      )
    };
    assert!(location(91.0, 0.0).is_err());
    assert!(location(0.0, -181.0).is_err());
    assert!(location(-90.0, 180.0).is_ok());

    let logcat = |lines: u32| parse("logcat_tail", json!({"device_id": "a", "lines": lines}));
    assert!(logcat(0).is_err());
    assert!(logcat(LOGCAT_MAX_LINES + 1).is_err());
    assert!(logcat(LOGCAT_MAX_LINES).is_ok());
  }

  #[test]
  fn screenshot_options_are_checked() {
    let shot = |extra: Value| {
      let mut args = json!({"device_id": "a"});
      args
        .as_object_mut()
        .expect("object")
        .extend(extra.as_object().expect("object").clone());
      parse("screenshot", args)
    };
    assert!(shot(json!({"max_width": 512, "format": "jpeg", "quality": 70})).is_ok());
    assert!(shot(json!({"max_width": 10})).is_err());
    assert!(shot(json!({"quality": 0})).is_err());
    assert!(shot(json!({"format": "gif"})).is_err());
  }

  #[test]
  fn host_paths_must_be_absolute() {
    assert!(parse("install_apk", json!({"device_id": "a", "path": "app.apk"})).is_err());
    assert!(
      parse(
        "screenshot",
        json!({"device_id": "a", "save_to_directory": "shots"})
      )
      .is_err()
    );
  }

  #[test]
  fn route_tools_check_their_arguments() {
    assert_eq!(
      parse("assign_route", json!({"device_id": "d"})),
      Ok(Op::AssignRoute(AssignArgs {
        device_id: "d".into(),
        route_id: None,
      })),
      "a missing route is direct"
    );
    assert_eq!(
      parse("assign_route", json!({"device_id": "d", "route_id": null})),
      Ok(Op::AssignRoute(AssignArgs {
        device_id: "d".into(),
        route_id: None,
      }))
    );
    assert!(parse("import_routes", json!({"text": "  "})).is_err());
    assert!(
      parse(
        "import_routes",
        json!({"text": "x".repeat(IMPORT_MAX_BYTES + 1)})
      )
      .is_err()
    );
    assert!(parse("add_proxy", json!({"protocol": "gopher"})).is_err());
    assert!(parse("delete_route", json!({"route_id": ""})).is_err());
  }

  #[test]
  fn route_arguments_never_print_a_secret() {
    let Ok(Op::AddProxy(add)) = parse(
      "add_proxy",
      json!({"link": "socks5://bob:hunter2@h:1", "password": "hunter2"}),
    ) else {
      panic!("parse");
    };
    assert!(!format!("{add:?}").contains("hunter2"));
    let Ok(op) = parse("import_routes", json!({"text": "bob:hunter2@h:1"})) else {
      panic!("parse");
    };
    assert!(!format!("{op:?}").contains("hunter2"));
  }
}
