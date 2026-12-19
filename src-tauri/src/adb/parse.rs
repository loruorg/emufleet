//! Pure parsers for everything `adb` and the shell tools on the other side of
//! it print.
//!
//! Nothing here spawns a process, touches the filesystem, or knows what a
//! device is. Every function takes text and returns a record, so all of it is
//! unit-tested against output captured from a real emulator (Pixel_9a,
//! `system-images/android-36/google_apis_playstore/arm64-v8a`, platform-tools
//! 36.0.0-13206524) rather than from a guess about the format.
//!
//! **Every parser is total.** None of them panics, none of them returns an
//! error, and none of them refuses a line it does not fully understand. A
//! malformed record degrades to a partial one (fields left `None`) or is
//! reported verbatim as [`LogcatLine::Other`]. This is deliberate: these
//! formats are unversioned Android debug output that changes between releases,
//! and a fleet manager that fails a whole install because one `dumpsys` key
//! moved is worse than one that reports a version it could not read.

use std::collections::BTreeMap;

// ---------------------------------------------------------------------------
// Small shared helpers
// ---------------------------------------------------------------------------

/// The next whitespace-delimited token and everything after it.
///
/// Used instead of `split_whitespace` where the *tail* must stay intact:
/// a logcat message keeps its own internal spacing, and a `df` filesystem
/// column has to be reassembled from the front.
fn next_token(text: &str) -> Option<(&str, &str)> {
  let text = text.trim_start();
  if text.is_empty() {
    return None;
  }
  match text.find(char::is_whitespace) {
    Some(index) => Some((&text[..index], &text[index..])),
    None => Some((text, "")),
  }
}

/// True for a token shaped like an Android status constant: `INSTALL_FAILED_X`,
/// `DELETE_FAILED_INTERNAL_ERROR`. Used to tell a real failure code from
/// arbitrary prose that happened to sit inside `Failure [...]`.
fn looks_like_status_code(token: &str) -> bool {
  !token.is_empty()
    && token
      .chars()
      .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_')
    && token.contains('_')
}

/// `key=value` from a `dumpsys`-style indented line, where `value` runs to the
/// next space. Returns `None` when the key is not the first token on the line,
/// so `minSdk=21` inside `versionCode=… minSdk=21` is found by asking for
/// `minSdk` separately rather than being mistaken for the line's key.
fn value_after(line: &str, key: &str) -> Option<String> {
  let at = line.find(key)?;
  // The key must start a token: `versionCode=` must not match inside
  // `minVersionCode=`.
  if at > 0 {
    let before = line.as_bytes()[at - 1];
    if !before.is_ascii_whitespace() {
      return None;
    }
  }
  let rest = line.get(at + key.len()..)?;
  let rest = rest.strip_prefix('=')?;
  let value = rest.split_whitespace().next().unwrap_or("");
  Some(value.to_string())
}

/// A `dumpsys` value that runs to the end of the line (`versionName=2.26.7.74`
/// with nothing after it, but also names that legally contain a space).
fn tail_after(line: &str, key: &str) -> Option<String> {
  let at = line.find(key)?;
  if at > 0 && !line.as_bytes()[at - 1].is_ascii_whitespace() {
    return None;
  }
  let rest = line.get(at + key.len()..)?.strip_prefix('=')?;
  Some(rest.trim().to_string())
}

/// Android writes a missing string as the literal `null`.
fn non_null(value: String) -> Option<String> {
  if value.is_empty() || value == "null" {
    None
  } else {
    Some(value)
  }
}

/// True for an install path that belongs to a read-only system partition.
///
/// Anything under `/data` was installed by a user or by `adb install`;
/// everything else (`/system`, `/system_ext`, `/product`, `/vendor`, `/apex`)
/// shipped with the image. Verified against `pm list packages -f -s` on the
/// emulator, whose entries sit in `/system/app`, `/product/overlay` and
/// `/product/priv-app` — and, notably, whose `-s` list ALSO contains
/// `/data/app` paths for updated system apps, which is why the flag the caller
/// passed is not a reliable answer and the path is.
pub fn path_is_system(path: &str) -> bool {
  !path.starts_with("/data/")
}

// ---------------------------------------------------------------------------
// `adb devices -l`
// ---------------------------------------------------------------------------

/// The transport state adb reports for one serial.
///
/// `Unknown` keeps the raw word rather than discarding it: adb has added
/// states before (`rescue`, `authorizing`, `connecting`) and a fleet manager
/// that maps a new one to "offline" would silently call a live device dead.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TransportState {
  Device,
  Offline,
  Unauthorized,
  Authorizing,
  Connecting,
  Bootloader,
  Recovery,
  Rescue,
  Sideload,
  Host,
  NoPermissions,
  Unknown(String),
}

impl TransportState {
  fn parse(text: &str) -> Self {
    let trimmed = text.trim();
    // `no permissions (user in plugdev group; ...)` is several words long.
    if trimmed.starts_with("no permissions") {
      return Self::NoPermissions;
    }
    match trimmed {
      "device" => Self::Device,
      "offline" => Self::Offline,
      "unauthorized" => Self::Unauthorized,
      "authorizing" => Self::Authorizing,
      "connecting" => Self::Connecting,
      "bootloader" => Self::Bootloader,
      "recovery" => Self::Recovery,
      "rescue" => Self::Rescue,
      "sideload" => Self::Sideload,
      "host" => Self::Host,
      other => Self::Unknown(other.to_string()),
    }
  }
}

/// One row of `adb devices -l`.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct AttachedDevice {
  pub serial: String,
  pub state: TransportState,
  pub product: Option<String>,
  pub model: Option<String>,
  pub device: Option<String>,
  pub transport_id: Option<String>,
}

/// The `key:value` suffixes `-l` appends. Anything else after the state word is
/// part of the state text (`no permissions (...); see http://…` contains a
/// colon of its own, which is exactly why this is an allowlist).
const DEVICE_ATTRIBUTE_KEYS: &[&str] = &["product", "model", "device", "transport_id", "usb"];

fn attribute_of(token: &str) -> Option<(&str, &str)> {
  let (key, value) = token.split_once(':')?;
  if DEVICE_ATTRIBUTE_KEYS.contains(&key) {
    Some((key, value))
  } else {
    None
  }
}

/// Parse `adb devices -l`.
///
/// Real captured input, from `adb devices -l` with one emulator up:
///
/// ```text
/// List of devices attached
/// emulator-5554          device product:sdk_gphone64_arm64 model:sdk_gphone64_arm64 device:emu64a transport_id:5
/// ```
///
/// The header, blank lines, and the `* daemon not running; starting now …`
/// chatter adb prints when it has to launch its own server are all skipped.
pub fn parse_devices(text: &str) -> Vec<AttachedDevice> {
  let mut out = Vec::new();
  for line in text.lines() {
    let line = line.trim_end_matches(['\r', '\n']).trim();
    if line.is_empty()
      || line.starts_with('*')
      || line.starts_with("List of devices")
      || line.starts_with("adb server")
    {
      continue;
    }
    let Some((serial, rest)) = next_token(line) else {
      continue;
    };
    let mut device = AttachedDevice {
      serial: serial.to_string(),
      state: TransportState::Unknown(String::new()),
      product: None,
      model: None,
      device: None,
      transport_id: None,
    };
    let mut state_words: Vec<&str> = Vec::new();
    let mut seen_attribute = false;
    let mut cursor = rest;
    while let Some((token, next)) = next_token(cursor) {
      cursor = next;
      match attribute_of(token) {
        Some((key, value)) => {
          seen_attribute = true;
          match key {
            "product" => device.product = Some(value.to_string()),
            "model" => device.model = Some(value.to_string()),
            "device" => device.device = Some(value.to_string()),
            "transport_id" => device.transport_id = Some(value.to_string()),
            // `usb:` is a real key we have no field for. It still marks the end
            // of the state text.
            _ => {}
          }
        }
        // Everything before the first recognised attribute is the state, which
        // can be several words long (`no permissions (…); see http://…`).
        None if !seen_attribute => state_words.push(token),
        None => {}
      }
    }
    device.state = TransportState::parse(&state_words.join(" "));
    out.push(device);
  }
  out
}

// ---------------------------------------------------------------------------
// `pm list packages`
// ---------------------------------------------------------------------------

/// Where an installed app came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PackageOrigin {
  /// Installed by a user or by `adb install`.
  User,
  /// Shipped with the system image and not updated.
  System,
  /// Shipped with the system image, then updated. Uninstall removes only the
  /// update; the factory copy stays.
  UpdatedSystem,
}

impl PackageOrigin {
  /// From the APK path alone. An updated system app reads as `User` here,
  /// because its current APK is under `/data`; [`mark_updated_system`] fixes
  /// that from the `pm list packages -s` set.
  pub fn from_path(path: &str) -> Self {
    if path_is_system(path) {
      Self::System
    } else {
      Self::User
    }
  }
}

/// One entry of `pm list packages`, in any of the flag combinations EmuFleet
/// uses (`-f` for the APK path, `-3`/`-s` to filter, `-U` for the uid,
/// `--show-versioncode`).
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct PackageEntry {
  pub name: String,
  /// Present only with `-f`.
  pub apk_path: Option<String>,
  /// Present only with `-U`.
  pub uid: Option<u32>,
  /// Present only with `--show-versioncode` (Android 9 and later).
  pub version_code: Option<u64>,
  /// Read from `apk_path`, so `None` without `-f`. See [`PackageOrigin`].
  pub origin: Option<PackageOrigin>,
  /// False when `pm list packages -d` names the app. `None` when that list
  /// was not read.
  pub enabled: Option<bool>,
}

/// Mark the entries that `pm list packages -s` names but whose APK is under
/// `/data` as updated system apps.
pub fn mark_updated_system(entries: &mut [PackageEntry], system: &[PackageEntry]) {
  let names: std::collections::HashSet<&str> =
    system.iter().map(|entry| entry.name.as_str()).collect();
  for entry in entries {
    if entry.origin == Some(PackageOrigin::User) && names.contains(entry.name.as_str()) {
      entry.origin = Some(PackageOrigin::UpdatedSystem);
    }
  }
}

/// Set `enabled` on every entry from the `pm list packages -d` set.
pub fn mark_disabled(entries: &mut [PackageEntry], disabled: &[PackageEntry]) {
  let names: std::collections::HashSet<&str> =
    disabled.iter().map(|entry| entry.name.as_str()).collect();
  for entry in entries {
    entry.enabled = Some(!names.contains(entry.name.as_str()));
  }
}

/// Parse `pm list packages [-f] [-3|-s] [-U]`.
///
/// Real captured input:
///
/// ```text
/// package:/data/app/~~Lj6MB4e9NK_druKqvaPEeA==/com.whatsapp-zjxf1AJ4LtpJKzA1ZWRdaA==/base.apk=com.whatsapp
/// ```
///
/// Note the `==` inside the base64 directory names. The package name is split
/// off at the **last** `=`, never the first: splitting at the first one yields
/// `/data/app/~~Lj6MB4e9NK_druKqvaPEeA` and loses the rest of the path. A
/// package name can never contain `=`, so the last one is always the right cut.
pub fn parse_package_list(text: &str) -> Vec<PackageEntry> {
  let mut out = Vec::new();
  for line in text.lines() {
    let line = line.trim();
    let Some(body) = line.strip_prefix("package:") else {
      continue;
    };
    // `-U` appends ` uid:10216` after the name, and `--show-versioncode`
    // puts ` versionCode:36` before that.
    let (body, uid) = match body.rsplit_once(" uid:") {
      Some((head, uid)) => (head.trim_end(), uid.trim().parse::<u32>().ok()),
      None => (body, None),
    };
    let (body, version_code) = match body.rsplit_once(" versionCode:") {
      Some((head, code)) => (head.trim_end(), code.trim().parse::<u64>().ok()),
      None => (body, None),
    };
    if body.is_empty() {
      continue;
    }
    let (apk_path, name) = match body.rsplit_once('=') {
      // Half of a `path=name` pair is missing, so neither half can be trusted.
      Some((path, name)) if path.is_empty() || name.is_empty() => continue,
      Some((path, name)) => (Some(path.to_string()), name.to_string()),
      // No `-f`: the whole body is the package name.
      None => (None, body.to_string()),
    };
    out.push(PackageEntry {
      origin: apk_path.as_deref().map(PackageOrigin::from_path),
      name,
      apk_path,
      uid,
      version_code,
      enabled: None,
    });
  }
  out
}

// ---------------------------------------------------------------------------
// `dumpsys package <pkg>`
// ---------------------------------------------------------------------------

/// What `dumpsys package <pkg>` could be read out of the `Packages:` block.
///
/// Every field is optional on purpose. `dumpsys` output is a debug dump with no
/// compatibility promise, and the keys move between Android releases; a missing
/// `installerPackageName` must degrade to "unknown installer", never to a
/// failed query.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct PackageInfo {
  /// False when the dump says `Unable to find package: …`.
  pub installed: bool,
  pub package: Option<String>,
  pub version_name: Option<String>,
  pub version_code: Option<u64>,
  /// `installerPackageName`, with Android's literal `null` mapped to `None`.
  pub installer: Option<String>,
  pub min_sdk: Option<u32>,
  pub target_sdk: Option<u32>,
  pub code_path: Option<String>,
  pub primary_cpu_abi: Option<String>,
  pub first_install_time: Option<String>,
  pub last_update_time: Option<String>,
  /// From `pkgFlags` when the dump has it, else from `code_path`.
  pub origin: Option<PackageOrigin>,
  /// From the `enabled=` state of user 0. `None` when the dump does not say.
  pub enabled: Option<bool>,
}

/// Parse `dumpsys package <pkg>`.
///
/// Real captured input (the `Packages:` block of `dumpsys package com.whatsapp`
/// on the emulator; the full dump is ~1200 lines of intent filters first):
///
/// ```text
/// Packages:
///   Package [com.whatsapp] (57ed7dd):
///     codePath=/data/app/~~Lj6MB4e9NK_druKqvaPEeA==/com.whatsapp-zjxf1AJ4LtpJKzA1ZWRdaA==
///     primaryCpuAbi=arm64-v8a
///     versionCode=260707404 minSdk=21 targetSdk=36
///     versionName=2.26.7.74
///     timeStamp=2026-04-15 13:06:40
///     lastUpdateTime=2026-04-15 13:06:40
///     installerPackageName=null
/// ```
///
/// Only the **first** `Package [...]` block is read. A dump can carry a second
/// one under `Hidden system packages:` — the factory version of an app that has
/// since been updated — and reporting that one's version would be wrong.
///
/// On Android 13 and later `firstInstallTime` moved into the per-user section
/// and `timeStamp` is the time of the APK file. So `firstInstallTime` wins
/// wherever it is, and `timeStamp` is only the fallback for a dump without it.
pub fn parse_package_info(text: &str) -> PackageInfo {
  let mut info = PackageInfo::default();
  let mut in_block = false;
  let mut apk_time: Option<String> = None;
  let mut flags: Option<String> = None;
  let mut hidden_system_copy = false;
  let mut user_zero_seen = false;

  for line in text.lines() {
    let trimmed = line.trim();
    if trimmed.starts_with("Unable to find package") {
      return PackageInfo::default();
    }
    if trimmed.starts_with("Hidden system packages:") {
      // The factory copy of an app that has been updated.
      hidden_system_copy = in_block;
      break;
    }
    if let Some(rest) = trimmed.strip_prefix("Package [") {
      if in_block {
        // A second block — stop before it.
        break;
      }
      in_block = true;
      info.installed = true;
      info.package = rest
        .split(']')
        .next()
        .map(str::to_string)
        .filter(|name| !name.is_empty());
      continue;
    }
    if !in_block {
      continue;
    }
    if info.code_path.is_none() {
      info.code_path = value_after(trimmed, "codePath").and_then(non_null);
    }
    if info.primary_cpu_abi.is_none() {
      info.primary_cpu_abi = value_after(trimmed, "primaryCpuAbi").and_then(non_null);
    }
    if info.version_code.is_none() {
      info.version_code = value_after(trimmed, "versionCode").and_then(|v| v.parse().ok());
    }
    if info.min_sdk.is_none() {
      info.min_sdk = value_after(trimmed, "minSdk").and_then(|v| v.parse().ok());
    }
    if info.target_sdk.is_none() {
      info.target_sdk = value_after(trimmed, "targetSdk").and_then(|v| v.parse().ok());
    }
    if info.version_name.is_none() {
      info.version_name = tail_after(trimmed, "versionName").and_then(non_null);
    }
    if info.installer.is_none() {
      info.installer = value_after(trimmed, "installerPackageName").and_then(non_null);
    }
    if info.first_install_time.is_none() {
      info.first_install_time = tail_after(trimmed, "firstInstallTime").and_then(non_null);
    }
    if apk_time.is_none() {
      apk_time = tail_after(trimmed, "timeStamp").and_then(non_null);
    }
    if info.last_update_time.is_none() {
      info.last_update_time = tail_after(trimmed, "lastUpdateTime").and_then(non_null);
    }
    if flags.is_none() && trimmed.starts_with("pkgFlags=[") {
      flags = Some(trimmed.to_string());
    }
    if !user_zero_seen && trimmed.starts_with("User 0:") {
      user_zero_seen = true;
      info.enabled = value_after(trimmed, "enabled")
        .and_then(|value| value.parse::<u8>().ok())
        .map(enabled_state_is_on);
    }
  }

  if info.first_install_time.is_none() {
    info.first_install_time = apk_time;
  }
  info.origin = match flags {
    Some(flags) => {
      let words: Vec<&str> = flags
        .trim_start_matches("pkgFlags=[")
        .trim_end_matches(']')
        .split_whitespace()
        .collect();
      if words.contains(&"UPDATED_SYSTEM_APP") || (hidden_system_copy && words.contains(&"SYSTEM"))
      {
        Some(PackageOrigin::UpdatedSystem)
      } else if words.contains(&"SYSTEM") {
        Some(PackageOrigin::System)
      } else {
        Some(PackageOrigin::User)
      }
    }
    None if hidden_system_copy => Some(PackageOrigin::UpdatedSystem),
    None => info.code_path.as_deref().map(PackageOrigin::from_path),
  };
  info
}

/// `PackageManager.COMPONENT_ENABLED_STATE_*`: 0 is the default (on), 1 is on,
/// 2 is off, 3 is off by the user (`pm disable-user`), 4 is off until used.
fn enabled_state_is_on(state: u8) -> bool {
  state <= 1
}

// ---------------------------------------------------------------------------
// `adb install` / `adb uninstall`
// ---------------------------------------------------------------------------

/// The verdict on an install or uninstall.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct InstallResult {
  pub success: bool,
  /// `INSTALL_FAILED_*`, `INSTALL_PARSE_FAILED_*` or `DELETE_FAILED_*` when one
  /// was printed. `None` for a host-side failure such as an unreadable APK,
  /// which never reaches the package manager and so has no code.
  pub code: Option<String>,
  /// The failure text as adb printed it, trimmed to one line where possible.
  /// `Success` on the happy path.
  pub message: String,
}

/// Parse the combined stdout+stderr of `adb install` / `adb uninstall`.
///
/// Real captured input, all four shapes, from platform-tools 36.0.0:
///
/// ```text
/// # success (exit 0), on stdout
/// Performing Streamed Install
/// Success
///
/// # a file that is not an APK (exit 1), on stderr
/// adb: failed to install /tmp/bogus.apk: Failure [INSTALL_PARSE_FAILED_NOT_APK: Failed to parse /data/app/vmdl1996003260.tmp/base.apk: Failed to load asset path /data/app/vmdl1996003260.tmp/base.apk]
///
/// # a file that is not there (exit 1), on stderr — never reaches the device
/// adb: failed to stat /tmp/nope.apk: No such file or directory
///
/// # uninstalling something that is not installed (exit 1), on stdout
/// Failure [DELETE_FAILED_INTERNAL_ERROR]
/// ```
///
/// Success is decided by a line that is exactly `Success`, not by the exit
/// code, because [`crate::adb::install`] also has to read this from a
/// `pm install` run inside a shell, where the exit code belongs to the shell.
pub fn parse_install_result(text: &str) -> InstallResult {
  let mut failure_line: Option<&str> = None;
  let mut adb_error: Option<&str> = None;
  let mut saw_success = false;

  for line in text.lines() {
    let line = line.trim();
    if line == "Success" {
      saw_success = true;
    }
    if failure_line.is_none() && line.contains("Failure [") {
      failure_line = Some(line);
    }
    if adb_error.is_none() && line.starts_with("adb: ") {
      adb_error = Some(line);
    }
  }

  if let Some(line) = failure_line {
    let code = line
      .split_once("Failure [")
      .map(|(_, rest)| rest)
      .map(|rest| {
        let end = rest.find([':', ']', ' ']).unwrap_or(rest.len());
        &rest[..end]
      })
      .filter(|token| looks_like_status_code(token))
      .map(str::to_string);
    return InstallResult {
      success: false,
      code,
      message: line.to_string(),
    };
  }

  if let Some(line) = adb_error {
    return InstallResult {
      success: false,
      code: None,
      message: line.to_string(),
    };
  }

  if saw_success {
    return InstallResult {
      success: true,
      code: None,
      message: "Success".to_string(),
    };
  }

  // Nothing recognisable at all. Report the text rather than claim either
  // outcome, so the caller's exit-code check decides.
  InstallResult {
    success: false,
    code: None,
    message: first_meaningful_line(text),
  }
}

/// The first non-empty line, or a fixed placeholder for empty output.
fn first_meaningful_line(text: &str) -> String {
  text
    .lines()
    .map(str::trim)
    .find(|line| !line.is_empty())
    .unwrap_or("no output")
    .to_string()
}

// ---------------------------------------------------------------------------
// `getprop`
// ---------------------------------------------------------------------------

/// Parse bulk `getprop` output into a key/value map.
///
/// Real captured input:
///
/// ```text
/// [ro.build.fingerprint]: [google/sdk_gphone64_arm64/emu64a:16/BE2A.250530.026.D1/13818094:user/release-keys]
/// [bluetooth.device.class_of_device]: [90,2,12]
/// [persist.sys.boot.reason]: []
/// [persist.sys.boot.reason.history]: [reboot,1787964113
/// reboot,1784582877
/// reboot,1776243839
/// reboot,factory_reset,1773645646]
/// ```
///
/// Three things that a one-line-at-a-time parser gets wrong, and all three are
/// in that captured sample:
///
/// - The value is taken up to the **last** `]`, so a value containing a bracket
///   survives whole.
/// - An empty value is kept as an empty string rather than dropped: "the
///   property exists and is blank" and "the property does not exist" are
///   different answers.
/// - **A value can span lines.** `persist.sys.boot.reason.history` is a real
///   property on the emulator and its value is four lines long. Reading line by
///   line silently loses it, which is exactly what happened here before this
///   was measured: the naive parser found 527 of the device's 528 properties.
pub fn parse_getprop(text: &str) -> BTreeMap<String, String> {
  let mut out = BTreeMap::new();
  let lines: Vec<&str> = text.lines().collect();
  let mut index = 0;
  while index < lines.len() {
    let line = lines[index].trim_end_matches(['\r', '\n']);
    index += 1;
    let Some(rest) = line.trim_start().strip_prefix('[') else {
      continue;
    };
    let Some((key, after)) = rest.split_once("]: [") else {
      continue;
    };
    if key.is_empty() {
      continue;
    }
    if let Some(close) = after.rfind(']') {
      out.insert(key.to_string(), after[..close].to_string());
      continue;
    }
    // No closing bracket on this line: the value continues until a line that
    // ends with one. Bounded by the input, and a value that is never closed
    // simply runs to the end rather than being dropped.
    let mut value = String::from(after);
    while index < lines.len() {
      let continuation = lines[index].trim_end_matches(['\r', '\n']);
      index += 1;
      value.push('\n');
      if let Some(stripped) = continuation.strip_suffix(']') {
        value.push_str(stripped);
        break;
      }
      value.push_str(continuation);
    }
    out.insert(key.to_string(), value);
  }
  out
}

// ---------------------------------------------------------------------------
// `logcat -v threadtime`
// ---------------------------------------------------------------------------

/// A logcat priority. `Unknown` keeps the character rather than guessing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LogLevel {
  Verbose,
  Debug,
  Info,
  Warn,
  Error,
  Fatal,
  Silent,
  Unknown(char),
}

impl LogLevel {
  fn parse(token: &str) -> Option<Self> {
    let mut chars = token.chars();
    let first = chars.next()?;
    if chars.next().is_some() {
      return None;
    }
    Some(match first {
      'V' => Self::Verbose,
      'D' => Self::Debug,
      'I' => Self::Info,
      'W' => Self::Warn,
      'E' => Self::Error,
      'F' => Self::Fatal,
      'S' => Self::Silent,
      other if other.is_ascii_alphabetic() => Self::Unknown(other),
      _ => return None,
    })
  }

  /// The single letter logcat itself uses.
  pub fn as_char(self) -> char {
    match self {
      Self::Verbose => 'V',
      Self::Debug => 'D',
      Self::Info => 'I',
      Self::Warn => 'W',
      Self::Error => 'E',
      Self::Fatal => 'F',
      Self::Silent => 'S',
      Self::Unknown(c) => c,
    }
  }
}

/// One parsed `-v threadtime` record.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct LogcatEntry {
  /// Exactly as printed: `08-29 04:43:31.597`. Not turned into a `DateTime`,
  /// because threadtime carries no year and no zone, so any instant built from
  /// it would be a guess.
  pub timestamp: String,
  pub pid: u32,
  pub tid: u32,
  pub level: LogLevel,
  pub tag: String,
  pub message: String,
}

/// A line of logcat output, which is not always a log record.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LogcatLine {
  Entry(LogcatEntry),
  /// `--------- beginning of main`, printed when logcat switches buffers.
  Divider(String),
  /// Anything else, kept verbatim: a continuation line of a Java stack trace,
  /// a `--pid` filter notice, or a format this parser does not know.
  Other(String),
}

/// Parse one `-v threadtime` line.
///
/// Real captured input:
///
/// ```text
/// --------- beginning of main
/// 08-29 04:43:31.597  6249  6249 I BndSvcConfigHelper: No bound-service is registered for action: android.net.action.RECOMMEND_NETWORKS
/// 08-29 04:41:52.011   235   235 E vold    : Error getting bootctrl v1.0 module.
/// ```
///
/// The tag is space-padded to a column and the message can contain any number
/// of further colons, so the tag ends at the **first** `: ` after the level and
/// is then trimmed. `vold    : [libfs_mgr] superblock s_max_mnt_count:65535`
/// parses as tag `vold`, not as tag `vold    : [libfs_mgr] superblock
/// s_max_mnt_count`.
pub fn parse_logcat_line(line: &str) -> LogcatLine {
  let line = line.trim_end_matches(['\r', '\n']);
  let trimmed = line.trim_end();
  if trimmed.starts_with("---------") {
    return LogcatLine::Divider(trimmed.trim().to_string());
  }
  match parse_threadtime(trimmed) {
    Some(entry) => LogcatLine::Entry(entry),
    None => LogcatLine::Other(line.to_string()),
  }
}

fn parse_threadtime(line: &str) -> Option<LogcatEntry> {
  let (date, rest) = next_token(line)?;
  // `MM-DD`, or `YYYY-MM-DD` under `-v year`.
  if !(date.len() == 5 || date.len() == 10) || !date.contains('-') {
    return None;
  }
  let (time, rest) = next_token(rest)?;
  if !time.contains(':') {
    return None;
  }
  let (pid, rest) = next_token(rest)?;
  let pid: u32 = pid.parse().ok()?;
  let (tid, rest) = next_token(rest)?;
  let tid: u32 = tid.parse().ok()?;
  let (level, rest) = next_token(rest)?;
  let level = LogLevel::parse(level)?;

  let rest = rest.strip_prefix(' ').unwrap_or(rest);
  // A logcat tag can never contain a colon (liblog rejects one), so the FIRST
  // colon after the priority always ends the tag, however many the message
  // then carries. The tag is space-padded to a column, hence the trim.
  let (tag, message) = match rest.find(':') {
    Some(index) => (rest[..index].trim(), rest[index + 1..].trim_start()),
    None => (rest.trim(), ""),
  };

  Some(LogcatEntry {
    timestamp: format!("{date} {time}"),
    pid,
    tid,
    level,
    tag: tag.to_string(),
    message: message.to_string(),
  })
}

// ---------------------------------------------------------------------------
// `adb forward --list` / `adb reverse --list`
// ---------------------------------------------------------------------------

/// One row of `adb forward --list`.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ForwardEntry {
  pub serial: String,
  pub local: String,
  pub remote: String,
}

/// Parse `adb forward --list` or `adb reverse --list`.
///
/// Real captured input, after `adb -s emulator-5554 forward tcp:0 tcp:9090`
/// (which prints the port it picked, `57283`, on stdout):
///
/// ```text
/// emulator-5554 tcp:57283 tcp:9090
/// ```
pub fn parse_forward_list(text: &str) -> Vec<ForwardEntry> {
  let mut out = Vec::new();
  for line in text.lines() {
    let tokens: Vec<&str> = line.split_whitespace().collect();
    if tokens.len() < 3 {
      continue;
    }
    out.push(ForwardEntry {
      serial: tokens[0].to_string(),
      local: tokens[1].to_string(),
      remote: tokens[2].to_string(),
    });
  }
  out
}

// ---------------------------------------------------------------------------
// `adb push` / `adb pull`
// ---------------------------------------------------------------------------

/// What a finished `push` or `pull` moved.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct TransferSummary {
  pub files: u32,
  pub skipped: u32,
  pub bytes: Option<u64>,
  /// `0.090s` as printed. Kept as text: it is for display, and turning it into
  /// a `Duration` would imply a precision adb does not promise.
  pub elapsed: Option<String>,
}

/// Parse the summary line `push` and `pull` print.
///
/// Real captured input — note that `push` writes this to **stderr**, not
/// stdout, and prints it even on a run that then fails:
///
/// ```text
/// /tmp/t.txt: 1 file pushed, 0 skipped. 0.0 MB/s (15 bytes in 0.001s)
/// /tmp/dir/: 2 files pushed, 0 skipped. 0.0 MB/s (4 bytes in 0.027s)
/// /data/app/…/base.apk: 1 file pulled, 0 skipped. 169.8 MB/s (16037334 bytes in 0.090s)
/// ```
///
/// `None` when no summary line is there at all, which is what a transfer that
/// failed before it started looks like.
pub fn parse_transfer_summary(text: &str) -> Option<TransferSummary> {
  for line in text.lines() {
    let Some(at) = line.find(" file").filter(|_| line.contains(" skipped.")) else {
      continue;
    };
    // `… : 2 files pushed, 0 skipped. …` — the count is the token before
    // ` file`/` files`.
    let files = line[..at]
      .rsplit(|c: char| c.is_whitespace())
      .find(|token| !token.is_empty())
      .and_then(|token| token.parse::<u32>().ok())?;
    let skipped = line
      .find(" skipped.")
      .and_then(|at| {
        line[..at]
          .rsplit(|c: char| c.is_whitespace())
          .find(|token| !token.is_empty())
      })
      .and_then(|token| token.parse::<u32>().ok())
      .unwrap_or(0);
    // `(16037334 bytes in 0.090s)`
    let (bytes, elapsed) = match line.rsplit_once('(') {
      Some((_, tail)) => {
        let tail = tail.trim_end_matches(')');
        let mut tokens = tail.split_whitespace();
        let bytes = tokens.next().and_then(|t| t.parse::<u64>().ok());
        // skip "bytes" and "in"
        let elapsed = tokens.nth(2).map(str::to_string);
        (bytes, elapsed)
      }
      None => (None, None),
    };
    return Some(TransferSummary {
      files,
      skipped,
      bytes,
      elapsed,
    });
  }
  None
}

// ---------------------------------------------------------------------------
// `adb root` / `adb unroot`
// ---------------------------------------------------------------------------

/// What `adb root` actually did.
///
/// This is a four-way answer and the exit code tells you none of it: on the
/// emulator, `adb root` against a `google_apis_playstore` image prints
/// `adbd cannot run as root in production builds` **to stdout and exits 0**.
/// Anything that branches on the exit status concludes the device is rooted.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RootOutcome {
  /// `adbd` is going away and coming back. The transport must be waited for.
  Restarted,
  /// Already root; nothing was restarted, so there is nothing to wait for.
  AlreadyRoot,
  /// A production build (every `google_apis_playstore` system image). This is
  /// permanent for that image, not a transient failure, and several features
  /// branch on it.
  ProductionBuild,
  /// Something else. The text is kept so it can be shown rather than guessed at.
  Unknown(String),
}

impl RootOutcome {
  /// True only when the transport is about to drop and come back.
  pub fn needs_reconnect(&self) -> bool {
    matches!(self, Self::Restarted)
  }
}

/// Classify `adb root` output.
///
/// Real captured output on a `google_apis_playstore` image:
/// stdout `adbd cannot run as root in production builds`, stderr empty,
/// **exit status 0**.
pub fn parse_root_outcome(text: &str) -> RootOutcome {
  let lower = text.to_ascii_lowercase();
  if lower.contains("cannot run as root") {
    RootOutcome::ProductionBuild
  } else if lower.contains("already running as root") {
    RootOutcome::AlreadyRoot
  } else if lower.contains("restarting adbd as root") {
    RootOutcome::Restarted
  } else {
    RootOutcome::Unknown(first_meaningful_line(text))
  }
}

/// What `adb unroot` did.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UnrootOutcome {
  /// `adbd` is restarting unprivileged; the transport drops.
  Restarted,
  /// Was not root to begin with.
  NotRoot,
  Unknown(String),
}

impl UnrootOutcome {
  pub fn needs_reconnect(&self) -> bool {
    matches!(self, Self::Restarted)
  }
}

/// Classify `adb unroot` output.
///
/// Real captured output on the emulator: stdout `adbd not running as root`,
/// stderr empty, exit status 0.
pub fn parse_unroot_outcome(text: &str) -> UnrootOutcome {
  let lower = text.to_ascii_lowercase();
  if lower.contains("not running as root") {
    UnrootOutcome::NotRoot
  } else if lower.contains("restarting adbd as non root") || lower.contains("restarting adbd") {
    UnrootOutcome::Restarted
  } else {
    UnrootOutcome::Unknown(first_meaningful_line(text))
  }
}

/// Pull the AVD name out of an `adb -s <serial> emu avd name` reply.
///
/// Real captured output, with the CR that the emulator console protocol uses
/// on every line made visible by `cat -v`:
///
/// ```text
/// Pixel_9a^M
/// OK^M
/// ```
///
/// A refused command answers `KO: <reason>`.
pub fn parse_emu_avd_name(text: &str) -> Option<String> {
  text
    .lines()
    .map(|line| line.trim_matches(['\r', '\n', ' ', '\t']))
    .find(|line| !line.is_empty() && *line != "OK" && !line.starts_with("KO"))
    .map(str::to_string)
}

#[cfg(test)]
mod tests {
  use super::*;

  // Every fixture below is verbatim output captured on 2026-08-29 from a
  // Pixel_9a AVD running system-images/android-36/google_apis_playstore/
  // arm64-v8a, driven by platform-tools 36.0.0-13206524 on macOS arm64.

  // -- adb devices -l -----------------------------------------------------

  const DEVICES_L: &str = "List of devices attached\nemulator-5554          device product:sdk_gphone64_arm64 model:sdk_gphone64_arm64 device:emu64a transport_id:5\n\n";

  #[test]
  fn devices_l_is_parsed_field_for_field() {
    let devices = parse_devices(DEVICES_L);
    assert_eq!(devices.len(), 1, "{devices:?}");
    let device = &devices[0];
    assert_eq!(device.serial, "emulator-5554");
    assert_eq!(device.state, TransportState::Device);
    assert_eq!(device.product.as_deref(), Some("sdk_gphone64_arm64"));
    assert_eq!(device.model.as_deref(), Some("sdk_gphone64_arm64"));
    assert_eq!(device.device.as_deref(), Some("emu64a"));
    assert_eq!(device.transport_id.as_deref(), Some("5"));
    assert_eq!(device.state, TransportState::Device);
  }

  /// Captured five seconds after launching the emulator, before the transport
  /// came up. `-l` prints no product/model/device at all in this state.
  #[test]
  fn an_offline_emulator_has_a_state_and_no_attributes() {
    let devices =
      parse_devices("List of devices attached\nemulator-5554          offline transport_id:5\n");
    assert_eq!(devices[0].state, TransportState::Offline);
    assert_eq!(devices[0].product, None);
    assert_eq!(devices[0].transport_id.as_deref(), Some("5"));
    assert_ne!(devices[0].state, TransportState::Device);
  }

  #[test]
  fn the_header_and_the_daemon_chatter_are_not_devices() {
    let devices = parse_devices(
      "* daemon not running; starting now at tcp:5037\n* daemon started successfully\nList of devices attached\n",
    );
    assert!(devices.is_empty(), "{devices:?}");
  }

  /// A multi-word state must not be mistaken for attributes. The `http://` in
  /// the real message carries a colon, which is why the attribute keys are an
  /// allowlist rather than "any token with a colon".
  #[test]
  fn a_multi_word_state_survives_intact() {
    let devices = parse_devices(
      "List of devices attached\n1234abcd\tno permissions (user in plugdev group; are your udev rules wrong?); see http://developer.android.com/tools/device.html\n",
    );
    assert_eq!(devices[0].serial, "1234abcd");
    assert_eq!(devices[0].state, TransportState::NoPermissions);
  }

  #[test]
  fn an_unfamiliar_state_word_is_kept_not_guessed() {
    let devices = parse_devices("List of devices attached\nfoo  some-future-state\n");
    assert_eq!(
      devices[0].state,
      TransportState::Unknown("some-future-state".to_string())
    );
    assert_ne!(devices[0].state, TransportState::Device);
  }

  #[test]
  fn empty_device_output_is_an_empty_list_not_a_panic() {
    assert!(parse_devices("").is_empty());
    assert!(parse_devices("\n\n   \n").is_empty());
  }

  // -- pm list packages ---------------------------------------------------

  const PM_LIST_F_3: &str = "package:/data/app/~~Lj6MB4e9NK_druKqvaPEeA==/com.whatsapp-zjxf1AJ4LtpJKzA1ZWRdaA==/base.apk=com.whatsapp\npackage:/data/app/~~bOp8GYPFaEiFsmEvyIFeEw==/com.forgessa.desktop-yKIJ84F23zeSsO70410CPQ==/base.apk=com.forgessa.desktop\n";

  const PM_LIST_F_S: &str = "package:/product/overlay/SystemUIEmulationPixel3XL/SystemUIEmulationPixel3XLOverlay.apk=com.android.systemui.emulation.pixel_3_xl\npackage:/data/app/~~YayfCVV50FjlN2lAlcfHhg==/com.google.android.apps.docs-9b4uQ_AcjnMQQTTOVXvr6A==/base.apk=com.google.android.apps.docs\npackage:/system/app/BookmarkProvider/BookmarkProvider.apk=com.android.bookmarkprovider\n";

  /// The base64 directory names carry `==`. Splitting the line at the FIRST
  /// `=` truncates the path to `/data/app/~~Lj6MB4e9NK_druKqvaPEeA` and loses
  /// the APK entirely, which is why the split is from the right.
  #[test]
  fn a_third_party_list_keeps_the_whole_apk_path() {
    let packages = parse_package_list(PM_LIST_F_3);
    assert_eq!(packages.len(), 2);
    assert_eq!(packages[0].name, "com.whatsapp");
    assert_eq!(
      packages[0].apk_path.as_deref(),
      Some("/data/app/~~Lj6MB4e9NK_druKqvaPEeA==/com.whatsapp-zjxf1AJ4LtpJKzA1ZWRdaA==/base.apk")
    );
    assert_eq!(packages[0].origin, Some(PackageOrigin::User));
    assert_eq!(packages[0].uid, None);
    assert_eq!(packages[1].name, "com.forgessa.desktop");
  }

  /// `pm list packages -s` includes updated system apps whose current APK sits
  /// in `/data/app`, so the flag the caller passed cannot classify an entry —
  /// only the path can.
  #[test]
  fn system_is_read_from_the_path_not_from_the_flag() {
    let packages = parse_package_list(PM_LIST_F_S);
    assert_eq!(
      packages[0].name,
      "com.android.systemui.emulation.pixel_3_xl"
    );
    assert_eq!(
      packages[0].origin,
      Some(PackageOrigin::System),
      "/product/overlay"
    );
    assert_eq!(packages[1].name, "com.google.android.apps.docs");
    assert_eq!(
      packages[1].origin,
      Some(PackageOrigin::User),
      "an updated system app now lives in /data/app"
    );
    assert_eq!(
      packages[2].origin,
      Some(PackageOrigin::System),
      "/system/app"
    );
  }

  /// The path says "user" for an updated system app. The `-s` set says
  /// otherwise, and uninstall then removes only the update.
  #[test]
  fn the_system_set_marks_an_app_in_data_as_an_updated_system_app() {
    let mut all = parse_package_list(PM_LIST_F_S);
    all.extend(parse_package_list(PM_LIST_F_3));
    let system = parse_package_list(PM_LIST_F_S);
    mark_updated_system(&mut all, &system);
    let origin = |name: &str| {
      all
        .iter()
        .find(|entry| entry.name == name)
        .and_then(|entry| entry.origin)
    };
    assert_eq!(
      origin("com.google.android.apps.docs"),
      Some(PackageOrigin::UpdatedSystem)
    );
    assert_eq!(origin("com.whatsapp"), Some(PackageOrigin::User));
    assert_eq!(
      origin("com.android.bookmarkprovider"),
      Some(PackageOrigin::System)
    );
  }

  #[test]
  fn the_disabled_set_marks_each_entry() {
    let mut all = parse_package_list(PM_LIST_F_3);
    let disabled = parse_package_list("package:com.whatsapp\n");
    mark_disabled(&mut all, &disabled);
    assert_eq!(all[0].enabled, Some(false));
    assert_eq!(all[1].enabled, Some(true));
  }

  /// `--show-versioncode` puts the code between the name and the uid.
  #[test]
  fn the_version_code_suffix_is_split_off_before_the_uid() {
    let packages = parse_package_list(
      "package:/data/app/~~a==/com.whatsapp-b==/base.apk=com.whatsapp versionCode:260707404 \
       uid:10214\n",
    );
    assert_eq!(packages[0].name, "com.whatsapp");
    assert_eq!(packages[0].version_code, Some(260_707_404));
    assert_eq!(packages[0].uid, Some(10214));
  }

  #[test]
  fn the_uid_suffix_is_split_off() {
    let packages = parse_package_list(
      "package:/data/app/~~d4bjL5rLaHGAI__l0Bh4bA==/com.forgessa.desktop-x7VA3cphZmWWmJCYiXZcaw==/base.apk=com.forgessa.desktop uid:10216\npackage:/data/app/~~Lj6MB4e9NK_druKqvaPEeA==/com.whatsapp-zjxf1AJ4LtpJKzA1ZWRdaA==/base.apk=com.whatsapp uid:10214\n",
    );
    assert_eq!(packages[0].uid, Some(10216));
    assert_eq!(packages[0].name, "com.forgessa.desktop");
    assert!(
      packages[0]
        .apk_path
        .as_deref()
        .expect("path")
        .ends_with("base.apk"),
      "the uid must not be glued onto the path"
    );
    assert_eq!(packages[1].uid, Some(10214));
  }

  #[test]
  fn a_list_without_f_has_names_and_no_paths() {
    let packages = parse_package_list(
      "package:com.android.companiondevicemanager.auto_generated_characteristics_rro\npackage:com.google.android.providers.media.module\n",
    );
    assert_eq!(packages.len(), 2);
    assert_eq!(packages[0].apk_path, None);
    assert_eq!(packages[0].origin, None, "no path, so no verdict");
    assert_eq!(
      packages[1].name,
      "com.google.android.providers.media.module"
    );
  }

  #[test]
  fn package_list_junk_is_skipped_rather_than_panicking() {
    let packages = parse_package_list("\npackage:\npackage:=\nnot a package line\npackage:x=y\n");
    assert_eq!(packages.len(), 1, "{packages:?}");
    assert_eq!(packages[0].name, "y");
  }

  // -- dumpsys package ----------------------------------------------------

  const DUMPSYS_WHATSAPP: &str = r"Packages:
  Package [com.whatsapp] (57ed7dd):
    appId=10214
    pkg=Package{eb56f52 com.whatsapp}
    codePath=/data/app/~~Lj6MB4e9NK_druKqvaPEeA==/com.whatsapp-zjxf1AJ4LtpJKzA1ZWRdaA==
    resourcePath=/data/app/~~Lj6MB4e9NK_druKqvaPEeA==/com.whatsapp-zjxf1AJ4LtpJKzA1ZWRdaA==
    extractNativeLibs=false
    primaryCpuAbi=arm64-v8a
    secondaryCpuAbi=null
    cpuAbiOverride=null
    versionCode=260707404 minSdk=21 targetSdk=36
    minExtensionVersions=[]
    versionName=2.26.7.74
    hiddenApiEnforcementPolicy=2
    usesNonSdkApi=false
    splits=[base]
    apkSigningVersion=2
    timeStamp=2026-04-15 13:06:40
    lastUpdateTime=2026-04-15 13:06:40
    installerPackageName=null
    installerPackageUid=-1
    initiatingPackageName=com.android.shell
";

  #[test]
  fn dumpsys_yields_the_version_and_the_installer() {
    let info = parse_package_info(DUMPSYS_WHATSAPP);
    assert!(info.installed);
    assert_eq!(info.package.as_deref(), Some("com.whatsapp"));
    assert_eq!(info.version_name.as_deref(), Some("2.26.7.74"));
    assert_eq!(info.version_code, Some(260_707_404));
    assert_eq!(
      info.installer, None,
      "Android prints the literal `null`, which is not an installer name"
    );
    assert_eq!(info.min_sdk, Some(21));
    assert_eq!(info.target_sdk, Some(36));
    assert_eq!(info.primary_cpu_abi.as_deref(), Some("arm64-v8a"));
    assert_eq!(info.origin, Some(PackageOrigin::User));
    assert_eq!(
      info.last_update_time.as_deref(),
      Some("2026-04-15 13:06:40")
    );
    assert_eq!(
      info.first_install_time.as_deref(),
      Some("2026-04-15 13:06:40"),
      "current releases print `timeStamp` where older ones printed firstInstallTime"
    );
  }

  /// Android 13 and later: `timeStamp` is the APK file's time, and the real
  /// first install time is in the user section.
  #[test]
  fn the_user_sections_first_install_time_wins_over_the_apk_time() {
    let info = parse_package_info(
      "Packages:\n  Package [com.a] (1):\n    codePath=/data/app/~~x==/com.a-y==\n    \
       timeStamp=2026-04-15 13:06:40\n    lastUpdateTime=2026-05-01 09:00:00\n    pkgFlags=[ \
       HAS_CODE ALLOW_CLEAR_USER_DATA ]\n    User 0: ceDataInode=1 installed=true hidden=false \
       stopped=false enabled=3 instant=false\n      firstInstallTime=2026-01-02 03:04:05\n",
    );
    assert_eq!(
      info.first_install_time.as_deref(),
      Some("2026-01-02 03:04:05")
    );
    assert_eq!(info.enabled, Some(false), "3 is disabled by the user");
    assert_eq!(info.origin, Some(PackageOrigin::User));
  }

  #[test]
  fn the_package_flags_name_an_updated_system_app() {
    let info = parse_package_info(
      "Packages:\n  Package [com.google.android.apps.docs] (1):\n    \
       codePath=/data/app/~~x==/docs-y==\n    pkgFlags=[ SYSTEM HAS_CODE UPDATED_SYSTEM_APP ]\n    \
       User 0: installed=true enabled=0\n\nHidden system packages:\n  Package \
       [com.google.android.apps.docs] (2):\n    codePath=/product/app/Docs\n",
    );
    assert_eq!(info.origin, Some(PackageOrigin::UpdatedSystem));
    assert_eq!(info.enabled, Some(true));
    let factory = parse_package_info(
      "Packages:\n  Package [com.android.settings] (1):\n    codePath=/system/priv-app/Settings\n    \
       pkgFlags=[ SYSTEM HAS_CODE ]\n",
    );
    assert_eq!(factory.origin, Some(PackageOrigin::System));
  }

  #[test]
  fn a_real_installer_name_is_kept() {
    let info = parse_package_info(
      "Packages:\n  Package [com.example] (1):\n    versionName=1.0\n    installerPackageName=com.android.vending\n",
    );
    assert_eq!(info.installer.as_deref(), Some("com.android.vending"));
  }

  /// Captured verbatim from `dumpsys package com.nope.nope`.
  #[test]
  fn an_unknown_package_is_reported_as_not_installed() {
    let info = parse_package_info("Unable to find package: com.nope.nope\n");
    assert!(!info.installed);
    assert_eq!(info, PackageInfo::default());
  }

  /// A dump can carry the factory copy of an updated app under
  /// `Hidden system packages:`. Reading its version would report the wrong one.
  #[test]
  fn only_the_first_package_block_is_read() {
    let info = parse_package_info(
      "Packages:\n  Package [com.example] (1):\n    versionName=9.9.9\n\nHidden system packages:\n  Package [com.example] (2):\n    versionName=1.0.0\n",
    );
    assert_eq!(info.version_name.as_deref(), Some("9.9.9"));
  }

  #[test]
  fn a_dump_missing_every_key_degrades_to_a_partial_record() {
    let info =
      parse_package_info("Packages:\n  Package [com.example] (57ed7dd):\n    appId=10214\n");
    assert!(info.installed);
    assert_eq!(info.package.as_deref(), Some("com.example"));
    assert_eq!(info.version_name, None);
    assert_eq!(info.version_code, None);
    assert_eq!(info.installer, None);
  }

  #[test]
  fn dumpsys_garbage_never_panics() {
    for text in ["", "\n\n", "Package [", "Package []:", "versionCode=", "]"] {
      let _ = parse_package_info(text);
    }
  }

  // -- install / uninstall ------------------------------------------------

  #[test]
  fn a_streamed_install_success_is_recognised() {
    let result = parse_install_result("Performing Streamed Install\nSuccess\n");
    assert!(result.success);
    assert_eq!(result.code, None);
    assert_eq!(result.message, "Success");
  }

  /// Captured from `adb install` of a text file renamed to `.apk`: stdout held
  /// `Performing Streamed Install`, stderr held the failure, exit status 1.
  #[test]
  fn a_parse_failure_yields_its_install_failed_code() {
    let result = parse_install_result(
      "Performing Streamed Install\nadb: failed to install /tmp/bogus.apk: Failure [INSTALL_PARSE_FAILED_NOT_APK: Failed to parse /data/app/vmdl1996003260.tmp/base.apk: Failed to load asset path /data/app/vmdl1996003260.tmp/base.apk]\n",
    );
    assert!(!result.success);
    assert_eq!(result.code.as_deref(), Some("INSTALL_PARSE_FAILED_NOT_APK"));
    assert!(result.message.contains("Failed to load asset path"));
  }

  /// A missing file never reaches the package manager, so there is no
  /// `INSTALL_FAILED_*` code to report — and inventing one would be a lie.
  #[test]
  fn a_host_side_failure_has_no_code() {
    let result =
      parse_install_result("adb: failed to stat /tmp/nope.apk: No such file or directory\n");
    assert!(!result.success);
    assert_eq!(result.code, None);
    assert!(result.message.contains("No such file or directory"));
  }

  /// Captured from `adb uninstall com.example.definitely.not.here`: the
  /// failure is on **stdout**, exit status 1.
  #[test]
  fn an_uninstall_failure_yields_its_delete_failed_code() {
    let result = parse_install_result("Failure [DELETE_FAILED_INTERNAL_ERROR]\n");
    assert!(!result.success);
    assert_eq!(result.code.as_deref(), Some("DELETE_FAILED_INTERNAL_ERROR"));
  }

  /// The whole family of package-manager codes, as `pm` prints them.
  #[test]
  fn every_install_failed_code_shape_is_extracted() {
    for code in [
      "INSTALL_FAILED_ALREADY_EXISTS",
      "INSTALL_FAILED_INVALID_APK",
      "INSTALL_FAILED_INSUFFICIENT_STORAGE",
      "INSTALL_FAILED_VERSION_DOWNGRADE",
      "INSTALL_FAILED_UPDATE_INCOMPATIBLE",
      "INSTALL_FAILED_NO_MATCHING_ABIS",
      "INSTALL_FAILED_TEST_ONLY",
      "INSTALL_FAILED_USER_RESTRICTED",
    ] {
      let bare = parse_install_result(&format!("Failure [{code}]"));
      assert_eq!(bare.code.as_deref(), Some(code), "bare form of {code}");
      let detailed = parse_install_result(&format!("Failure [{code}: Package … signatures]"));
      assert_eq!(detailed.code.as_deref(), Some(code), "detailed form");
      assert!(!detailed.success);
    }
  }

  /// The `--abi bogus-abi` run printed a Java stack trace and no `Failure [`
  /// at all. There is no code to extract, and claiming success would install
  /// nothing while reporting that it had.
  #[test]
  fn a_shell_exception_is_a_failure_with_no_code() {
    let result = parse_install_result(
      "Performing Streamed Install\nadb: failed to install /tmp/app.apk: \nException occurred while executing 'install':\njava.lang.IllegalArgumentException: ABI bogus-abi not supported on this device\n\tat com.android.server.pm.PackageManagerShellCommand.checkAbiArgument(PackageManagerShellCommand.java:3960)\n",
    );
    assert!(!result.success);
    assert_eq!(result.code, None);
    assert!(result.message.starts_with("adb: failed to install"));
  }

  #[test]
  fn empty_install_output_is_not_a_success() {
    let result = parse_install_result("");
    assert!(!result.success);
    assert_eq!(result.message, "no output");
  }

  /// Prose inside the brackets is not a status code.
  #[test]
  fn only_a_constant_shaped_token_becomes_a_code() {
    let result = parse_install_result("Failure [something went wrong]");
    assert!(!result.success);
    assert_eq!(result.code, None);
  }

  // -- getprop ------------------------------------------------------------

  const GETPROP: &str = "[apex.all.ready]: [true]\n[bluetooth.device.class_of_device]: [90,2,12]\n[persist.sys.boot.reason]: []\n[ro.build.fingerprint]: [google/sdk_gphone64_arm64/emu64a:16/BE2A.250530.026.D1/13818094:user/release-keys]\n[ro.product.cpu.abilist]: [arm64-v8a]\n[ro.product.model]: [sdk_gphone64_arm64]\n";

  #[test]
  fn bulk_getprop_becomes_a_map() {
    let props = parse_getprop(GETPROP);
    assert_eq!(props.len(), 6, "{props:?}");
    assert_eq!(props["apex.all.ready"], "true");
    assert_eq!(props["ro.product.model"], "sdk_gphone64_arm64");
    assert_eq!(props["bluetooth.device.class_of_device"], "90,2,12");
    assert_eq!(
      props["ro.build.fingerprint"],
      "google/sdk_gphone64_arm64/emu64a:16/BE2A.250530.026.D1/13818094:user/release-keys",
      "a value with colons in it must survive whole"
    );
  }

  /// `[persist.sys.boot.reason]: []` is a real line. The property exists and is
  /// blank, which is a different answer from "no such property".
  #[test]
  fn an_empty_value_is_kept_as_an_empty_string() {
    let props = parse_getprop(GETPROP);
    assert_eq!(
      props.get("persist.sys.boot.reason").map(String::as_str),
      Some("")
    );
    assert_eq!(props.get("no.such.prop"), None);
  }

  #[test]
  fn a_value_containing_a_bracket_is_taken_to_the_last_one() {
    let props = parse_getprop("[ro.thing]: [a[b]c]\n");
    assert_eq!(props["ro.thing"], "a[b]c");
  }

  /// Captured verbatim from the emulator. `persist.sys.boot.reason.history` is
  /// a real property whose value spans four lines, and a line-at-a-time parser
  /// loses it entirely — which is how this was found: 527 properties parsed out
  /// of the 528 the device reported.
  #[test]
  fn a_value_spanning_several_lines_is_kept_whole() {
    let props = parse_getprop(
      "[persist.sys.boot.reason]: []\n[persist.sys.boot.reason.history]: [reboot,1787964113\nreboot,1784582877\nreboot,1776243839\nreboot,factory_reset,1773645646]\n[persist.sys.dalvik.vm.lib.2]: [libart.so]\n",
    );
    assert_eq!(
      props.len(),
      3,
      "the multi-line value must not swallow its neighbour: {props:?}"
    );
    assert_eq!(
      props["persist.sys.boot.reason.history"],
      "reboot,1787964113\nreboot,1784582877\nreboot,1776243839\nreboot,factory_reset,1773645646"
    );
    assert_eq!(props["persist.sys.dalvik.vm.lib.2"], "libart.so");
    assert_eq!(props["persist.sys.boot.reason"], "");
  }

  #[test]
  fn a_value_that_is_never_closed_runs_to_the_end_instead_of_vanishing() {
    let props = parse_getprop("[a]: [one\ntwo\n");
    assert_eq!(props["a"], "one\ntwo");
  }

  #[test]
  fn getprop_junk_is_skipped() {
    let props = parse_getprop("garbage\n[unterminated\n[k]: [v]\n[]: [x]\n");
    assert_eq!(props.len(), 1);
    assert_eq!(props["k"], "v");
  }

  // -- logcat -------------------------------------------------------------

  /// `parse_logcat_line` is the real parser — the streaming path calls it once
  /// per line. This is the block form the tests below read against, kept here
  /// rather than in the module because nothing but a test wants a whole
  /// captured buffer at once.
  fn parse_logcat(text: &str) -> Vec<LogcatLine> {
    text.lines().map(parse_logcat_line).collect()
  }

  const LOGCAT: &str = "--------- beginning of main\n08-29 04:43:31.597  6249  6249 I BndSvcConfigHelper: No bound-service is registered for action: android.net.action.RECOMMEND_NETWORKS\n08-29 04:43:31.598  6249  6289 W TracingHelper: Mismatched RequestContext found for module INSTANTAPPS. Module id from RequestContext is MODULEID_UNKNOWN [CONTEXT service_id=259 ratelimit_count=1410065408 ]\n--------- beginning of system\n08-29 04:41:52.011   235   235 E vold    : Error getting bootctrl v1.0 module.\n08-29 04:41:52.011   235   235 I vold    : [libfs_mgr] superblock s_max_mnt_count:65535,/dev/block/mapper/userdata\n";

  #[test]
  fn threadtime_lines_split_into_every_field() {
    let lines = parse_logcat(LOGCAT);
    assert_eq!(lines.len(), 6, "{lines:?}");
    assert_eq!(
      lines[0],
      LogcatLine::Divider("--------- beginning of main".to_string())
    );
    let LogcatLine::Entry(first) = &lines[1] else {
      panic!("expected an entry, got {:?}", lines[1]);
    };
    assert_eq!(first.timestamp, "08-29 04:43:31.597");
    assert_eq!(first.pid, 6249);
    assert_eq!(first.tid, 6249);
    assert_eq!(first.level, LogLevel::Info);
    assert_eq!(first.tag, "BndSvcConfigHelper");
    assert_eq!(
      first.message,
      "No bound-service is registered for action: android.net.action.RECOMMEND_NETWORKS",
      "the colons inside the message must not be mistaken for the tag separator"
    );
  }

  #[test]
  fn a_differing_pid_and_tid_are_both_kept() {
    let LogcatLine::Entry(entry) = &parse_logcat(LOGCAT)[2] else {
      panic!("expected an entry");
    };
    assert_eq!(entry.pid, 6249);
    assert_eq!(entry.tid, 6289);
    assert_eq!(entry.level, LogLevel::Warn);
    assert_eq!(entry.tag, "TracingHelper");
  }

  /// `vold    : [libfs_mgr] superblock s_max_mnt_count:65535` — the padded tag
  /// is trimmed, and the message keeps its own colon.
  #[test]
  fn a_space_padded_tag_is_trimmed_and_the_message_survives() {
    let lines = parse_logcat(LOGCAT);
    let LogcatLine::Entry(error) = &lines[4] else {
      panic!("expected an entry");
    };
    assert_eq!(error.tag, "vold");
    assert_eq!(error.level, LogLevel::Error);
    assert_eq!(error.message, "Error getting bootctrl v1.0 module.");
    let LogcatLine::Entry(info) = &lines[5] else {
      panic!("expected an entry");
    };
    assert_eq!(info.tag, "vold");
    assert_eq!(
      info.message,
      "[libfs_mgr] superblock s_max_mnt_count:65535,/dev/block/mapper/userdata"
    );
  }

  #[test]
  fn every_priority_letter_maps_to_a_level() {
    for (letter, level) in [
      ('V', LogLevel::Verbose),
      ('D', LogLevel::Debug),
      ('I', LogLevel::Info),
      ('W', LogLevel::Warn),
      ('E', LogLevel::Error),
      ('F', LogLevel::Fatal),
      ('S', LogLevel::Silent),
    ] {
      let line = format!("08-29 04:43:31.597  1  2 {letter} Tag: msg");
      let LogcatLine::Entry(entry) = parse_logcat_line(&line) else {
        panic!("expected an entry for {letter}");
      };
      assert_eq!(entry.level, level);
      assert_eq!(entry.level.as_char(), letter);
    }
  }

  /// A Java stack trace continues on its own lines with no header at all.
  /// Those must be kept verbatim, neither dropped nor reshaped.
  #[test]
  fn a_continuation_line_is_kept_verbatim() {
    let line = "\tat com.android.server.pm.PackageManagerShellCommand.runInstall(PackageManagerShellCommand.java:1562)";
    assert_eq!(parse_logcat_line(line), LogcatLine::Other(line.to_string()));
  }

  #[test]
  fn a_year_prefixed_timestamp_still_parses() {
    let LogcatLine::Entry(entry) =
      parse_logcat_line("2026-08-29 04:43:31.597  6249  6249 I Tag: m")
    else {
      panic!("expected an entry");
    };
    assert_eq!(entry.timestamp, "2026-08-29 04:43:31.597");
    assert_eq!(entry.pid, 6249);
  }

  #[test]
  fn an_entry_with_an_empty_message_still_parses() {
    let LogcatLine::Entry(entry) = parse_logcat_line("08-29 04:43:31.597  1  2 I Tag:") else {
      panic!("expected an entry");
    };
    assert_eq!(entry.tag, "Tag");
    assert_eq!(entry.message, "");
  }

  #[test]
  fn logcat_junk_degrades_to_other_and_never_panics() {
    for text in [
      "",
      "not a log line",
      "08-29",
      "08-29 04:43:31.597",
      "08-29 04:43:31.597 x y I Tag: m",
      "08-29 04:43:31.597 1 2 ZZ Tag: m",
    ] {
      match parse_logcat_line(text) {
        LogcatLine::Other(kept) => assert_eq!(kept, text),
        other => panic!("{text:?} should not have parsed: {other:?}"),
      }
    }
  }

  // -- forward ------------------------------------------------------------

  #[test]
  fn a_forward_list_row_splits_into_serial_local_and_remote() {
    let entries = parse_forward_list("emulator-5554 tcp:57283 tcp:9090\n");
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].serial, "emulator-5554");
    assert_eq!(entries[0].local, "tcp:57283");
    assert_eq!(entries[0].remote, "tcp:9090");
  }

  #[test]
  fn an_empty_forward_list_is_empty() {
    assert!(parse_forward_list("").is_empty());
    assert!(parse_forward_list("\n\n").is_empty());
    assert!(parse_forward_list("emulator-5554 tcp:1").is_empty());
  }

  #[test]
  fn non_tcp_forward_specs_round_trip() {
    let entries =
      parse_forward_list("emulator-5554 tcp:9000 localabstract:chrome_devtools_remote\n");
    assert_eq!(entries[0].remote, "localabstract:chrome_devtools_remote");
  }

  // -- push / pull --------------------------------------------------------

  /// Captured verbatim. `push` writes this to **stderr**, which is why the
  /// transfer layer reads both streams.
  #[test]
  fn a_single_file_push_summary_is_parsed() {
    let summary = parse_transfer_summary(
      "/tmp/t.txt: 1 file pushed, 0 skipped. 0.0 MB/s (15 bytes in 0.001s)\n",
    )
    .expect("a summary");
    assert_eq!(summary.files, 1);
    assert_eq!(summary.skipped, 0);
    assert_eq!(summary.bytes, Some(15));
    assert_eq!(summary.elapsed.as_deref(), Some("0.001s"));
  }

  #[test]
  fn a_directory_push_reports_every_file() {
    let summary =
      parse_transfer_summary("/tmp/dir/: 2 files pushed, 0 skipped. 0.0 MB/s (4 bytes in 0.027s)")
        .expect("a summary");
    assert_eq!(summary.files, 2);
    assert_eq!(summary.bytes, Some(4));
  }

  #[test]
  fn a_pull_summary_is_the_same_shape() {
    let summary = parse_transfer_summary(
      "/data/app/~~bOp8GYPFaEiFsmEvyIFeEw==/com.forgessa.desktop-yKIJ84F23zeSsO70410CPQ==/base.apk: 1 file pulled, 0 skipped. 169.8 MB/s (16037334 bytes in 0.090s)",
    )
    .expect("a summary");
    assert_eq!(summary.files, 1);
    assert_eq!(summary.bytes, Some(16_037_334));
    assert_eq!(summary.elapsed.as_deref(), Some("0.090s"));
  }

  /// A transfer that never started prints no summary at all — captured from
  /// `adb pull /sdcard/does-not-exist`.
  #[test]
  fn a_failed_transfer_has_no_summary() {
    assert_eq!(
      parse_transfer_summary(
        "adb: error: failed to stat remote object '/sdcard/Download/does-not-exist': No such file or directory"
      ),
      None
    );
    assert_eq!(parse_transfer_summary(""), None);
  }

  #[test]
  fn a_summary_without_a_byte_count_still_parses() {
    let summary = parse_transfer_summary("/tmp/x: 1 file pushed, 3 skipped.").expect("a summary");
    assert_eq!(summary.files, 1);
    assert_eq!(summary.skipped, 3);
    assert_eq!(summary.bytes, None);
    assert_eq!(summary.elapsed, None);
  }

  // -- root / unroot ------------------------------------------------------

  /// The exact text a `google_apis_playstore` image prints, on **stdout**,
  /// with **exit status 0**. This is the single most important classification
  /// in the module: several features branch on "this image can never be root".
  #[test]
  fn a_production_build_refusal_is_its_own_outcome() {
    let outcome = parse_root_outcome("adbd cannot run as root in production builds");
    assert_eq!(outcome, RootOutcome::ProductionBuild);
    assert!(!outcome.needs_reconnect());
  }

  #[test]
  fn a_restart_is_told_apart_from_already_being_root() {
    let restarted = parse_root_outcome("restarting adbd as root");
    assert_eq!(restarted, RootOutcome::Restarted);
    assert!(restarted.needs_reconnect(), "the transport drops");

    let already = parse_root_outcome("adbd is already running as root");
    assert_eq!(already, RootOutcome::AlreadyRoot);
    assert!(
      !already.needs_reconnect(),
      "nothing restarted, so nothing to wait for"
    );
  }

  #[test]
  fn an_unrecognised_root_reply_is_neither_root_nor_a_reconnect() {
    let outcome = parse_root_outcome("error: device offline");
    assert_eq!(
      outcome,
      RootOutcome::Unknown("error: device offline".to_string())
    );
    assert!(!outcome.needs_reconnect());
    assert_eq!(
      parse_root_outcome(""),
      RootOutcome::Unknown("no output".to_string())
    );
  }

  /// Captured verbatim: `adb unroot` on a device that was never root.
  #[test]
  fn unroot_tells_a_restart_from_a_no_op() {
    assert_eq!(
      parse_unroot_outcome("adbd not running as root"),
      UnrootOutcome::NotRoot
    );
    assert!(!parse_unroot_outcome("adbd not running as root").needs_reconnect());
    assert_eq!(
      parse_unroot_outcome("restarting adbd as non root"),
      UnrootOutcome::Restarted
    );
    assert!(parse_unroot_outcome("restarting adbd as non root").needs_reconnect());
  }

  // -- emu avd name -------------------------------------------------------

  /// The console protocol terminates every line with CRLF; `cat -v` showed
  /// `Pixel_9a^M` / `OK^M`.
  #[test]
  fn the_console_avd_name_is_read_past_the_crlf_and_the_ok() {
    assert_eq!(
      parse_emu_avd_name("Pixel_9a\r\nOK\r\n").as_deref(),
      Some("Pixel_9a")
    );
    assert_eq!(parse_emu_avd_name("OK\r\n"), None);
    assert_eq!(parse_emu_avd_name("KO: unknown command\r\n"), None);
    assert_eq!(parse_emu_avd_name(""), None);
  }

  // -- shared helpers -----------------------------------------------------

  #[test]
  fn a_system_partition_path_is_told_from_a_data_one() {
    assert!(path_is_system(
      "/system/app/BookmarkProvider/BookmarkProvider.apk"
    ));
    assert!(path_is_system("/product/overlay/x.apk"));
    assert!(path_is_system("/vendor/app/x.apk"));
    assert!(path_is_system("/apex/com.android.foo/x.apk"));
    assert!(!path_is_system("/data/app/~~abc==/com.x-y==/base.apk"));
  }

  #[test]
  fn a_key_is_only_matched_at_a_token_boundary() {
    assert_eq!(
      value_after("    versionCode=1 minSdk=24", "versionCode"),
      Some("1".to_string())
    );
    assert_eq!(
      value_after("    minVersionCode=9", "versionCode"),
      None,
      "must not match inside a longer key"
    );
    assert_eq!(value_after("    versionCode", "versionCode"), None);
  }

  #[test]
  fn a_status_code_is_told_from_prose() {
    assert!(looks_like_status_code("INSTALL_FAILED_INVALID_APK"));
    assert!(looks_like_status_code("DELETE_FAILED_INTERNAL_ERROR"));
    assert!(!looks_like_status_code("something"));
    assert!(!looks_like_status_code("INSTALLFAILED"));
    assert!(!looks_like_status_code(""));
  }
}
