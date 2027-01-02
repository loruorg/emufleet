//! What BareAPK can do, as typed calls. This file is the only one that knows
//! the names and the JSON of `bareapk driver`.

use super::apk::Maker;
use super::driver::{CallError, Driver};
use super::model::{Failure, FailureKind, Theme};
use crate::phones::values::{self, Object};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::time::Duration;
use tokio::sync::mpsc;

/// Pixels of an icon, for a tile on a sharp screen.
pub const ICON_PIXELS: u32 = 192;

/// For answers that need no app and no network.
const QUICK: Duration = Duration::from_secs(30);
/// For an action on an app. `wait_for` has a time limit of its own.
const ACTION: Duration = Duration::from_secs(90);

/// The options of a start.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Start {
  pub apk: PathBuf,
  pub splits: Vec<PathBuf>,
  pub profile: String,
  pub window: bool,
  /// The title of the window: the name that a person gave.
  pub title: String,
  pub dark: bool,
  pub follow_theme: bool,
  pub host_notifications: bool,
  pub sound: bool,
  pub microphone: bool,
  pub offline: bool,
  /// The phone that the app sees, see [`device`].
  #[serde(skip_serializing_if = "Option::is_none")]
  pub device: Option<Object>,
  #[serde(skip_serializing_if = "Option::is_none")]
  pub proxy: Option<String>,
  #[serde(skip_serializing_if = "Option::is_none")]
  pub shared_folder: Option<String>,
  /// Where adb can connect to the app, on 127.0.0.1.
  #[serde(skip_serializing_if = "Option::is_none")]
  pub adb_port: Option<u16>,
}

impl Start {
  pub fn theme(mut self, theme: Theme) -> Self {
    self.follow_theme = theme == Theme::System;
    self.dark = theme == Theme::Dark;
    self
  }
}

#[derive(Debug, Deserialize)]
struct Started {
  id: String,
}

/// What an APK is.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Inspected {
  pub package: String,
  pub label: String,
  #[serde(default)]
  pub version_name: String,
  pub version_code: i64,
  /// Base64 of a PNG, when it can be drawn from the file alone.
  #[serde(default)]
  icon: Option<String>,
  /// SHA-256 of the certificates.
  #[serde(default)]
  signers: Option<Vec<String>>,
  #[serde(default)]
  lineage: Vec<String>,
  /// The processor types that it has machine code for.
  #[serde(default)]
  pub abis: Option<Vec<String>>,
}

impl Inspected {
  pub fn icon(&self) -> Option<Vec<u8>> {
    STANDARD.decode(self.icon.as_ref()?).ok()
  }

  pub fn maker(&self) -> Option<Maker> {
    Some(Maker {
      signers: self.signers.clone()?,
      lineage: self.lineage.clone(),
    })
  }
}

/// The Android files.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub struct Platform {
  pub installed: bool,
  #[serde(default)]
  pub abis: Vec<String>,
  #[serde(default)]
  pub download_size: Option<u64>,
  /// `None` from a program that does not get one.
  #[serde(default)]
  pub browser: Option<Browser>,
}

impl Platform {
  /// Apps can show web pages.
  pub fn has_browser(&self) -> bool {
    self
      .browser
      .as_ref()
      .is_none_or(|browser| browser.installed)
  }

  /// The browser that setup gets next to what else is missing.
  pub fn browser_to_get(&self) -> Option<&Browser> {
    self
      .browser
      .as_ref()
      .filter(|browser| !browser.installed && browser.reason.as_deref() != Some("unsupported"))
  }

  /// Apps can start, and setup has more for this computer: a browser that is
  /// newer than the one it got, or a part that a newer BareAPK uses, such as
  /// Vulkan for the games on a Mac.
  pub fn has_news(&self) -> bool {
    let has_old_browser = self
      .browser
      .as_ref()
      .is_some_and(|browser| browser.reason.as_deref() == Some("outdated"));
    self.installed && (has_old_browser || self.download_size.is_some_and(|size| size > 0))
  }
}

/// The browser that shows the web pages of apps: one of the computer, or the
/// one that setup got.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub struct Browser {
  pub installed: bool,
  /// `missing`, `outdated`, or `unsupported` when there is none for this
  /// computer.
  #[serde(default)]
  pub reason: Option<String>,
  #[serde(default)]
  pub download_size: Option<u64>,
  /// The address of its terms.
  #[serde(default)]
  pub terms: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum SetupEvent {
  Download {
    done: u64,
    total: u64,
  },
  Verify {
    done: u64,
    total: u64,
  },
  Unpack {
    done: u64,
    total: u64,
  },
  /// The connection is lost. BareAPK tries again by itself.
  Interrupted,
  /// Another setup on this computer runs first.
  Waiting,
  Prepare,
  Finished {
    /// Apps start, but slower than they could.
    #[serde(default)]
    warning: Option<String>,
  },
  #[serde(other)]
  Other,
}

/// What an app tells.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum Event {
  FirstFrame,
  Log {
    #[serde(default)]
    level: String,
    #[serde(default)]
    tag: String,
    #[serde(default)]
    message: String,
  },
  /// A file that is an app was dropped on the window.
  OpenApp {
    path: PathBuf,
  },
  /// The app installs another one, and a person has agreed. The files belong
  /// to us now.
  InstallApp {
    number: u32,
    files: Vec<PathBuf>,
  },
  /// The app needs something that is not here, see [`super::browser`].
  Needs {
    what: String,
    #[serde(default)]
    message: String,
  },
  Ended(Ended),
  /// Among them `open_url`: a session with a window opens the address by
  /// itself.
  #[serde(other)]
  Other,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(tag = "reason", rename_all = "snake_case")]
pub enum Ended {
  /// We asked for it, or a person closed the window.
  Stopped,
  Finished {
    code: i32,
  },
  Crashed {
    trace: String,
  },
}

/// The failure to show for a refusal of BareAPK.
fn failure(error: CallError) -> Failure {
  let refusal = match error {
    CallError::Refused(refusal) => refusal,
    CallError::Gone(errors) => return gone().detail(errors),
  };
  if is_disk_full(&refusal.message) {
    return Failure::disk_full().detail(refusal.message);
  }
  match refusal.kind.as_str() {
    // Its words name commands of BareAPK, which nobody has here.
    "setup_needed" => setup_needed().detail(refusal.message),
    "missing_abi" => Failure {
      abi: refusal.abi,
      ..Failure::new(
        FailureKind::MissingAbi,
        "This app was made for another type of processor and needs one more download.",
      )
      .detail(refusal.message)
    },
    "unsupported" => Failure::new(FailureKind::Unsupported, refusal.message),
    "not_found" => Failure::new(FailureKind::NotFound, refusal.message),
    _ => Failure::other(refusal.message),
  }
}

pub fn setup_needed() -> Failure {
  Failure::new(
    FailureKind::SetupNeeded,
    "EmuFleet has to download what Android apps need, once.",
  )
}

/// Setup has ended without the browser that an app needs. `reason` is what
/// BareAPK said.
pub fn no_browser(reason: &str) -> Failure {
  let failure = if is_network(reason) {
    Failure::new(
      FailureKind::Network,
      "The browser for web pages could not be downloaded from Google. Check the internet connection and try again.",
    )
  } else {
    install_browser()
  };
  failure.detail(reason)
}

/// Only a person can get a browser for this computer.
pub fn install_browser() -> Failure {
  Failure::new(
    FailureKind::BrowserMissing,
    "Its web pages need Google Chrome, Chromium, Microsoft Edge or Brave. Install one of them, then open the app again.",
  )
}

/// The program is not there any more.
pub fn gone() -> Failure {
  Failure::other("The program that runs the apps has stopped. Open the app again.")
}

/// The systems name it, and BareAPK passes their words on.
fn is_disk_full(message: &str) -> bool {
  [
    "No space left",
    "os error 28",
    "os error 112",
    "not enough space",
  ]
  .iter()
  .any(|words| message.contains(words))
}

/// Ask and wait for at most `limit`.
async fn ask(
  driver: &Driver,
  method: &str,
  params: Value,
  limit: Duration,
) -> Result<Result<Value, CallError>, Failure> {
  tokio::time::timeout(limit, driver.call(method, params, None))
    .await
    .map_err(|_| {
      Failure::other("The program that runs the apps does not answer. Try again.")
        .detail(format!("{method} took longer than {} s", limit.as_secs()))
    })
}

async fn call<T: DeserializeOwned>(
  driver: &Driver,
  method: &str,
  params: Value,
  limit: Duration,
) -> Result<T, Failure> {
  read(
    method,
    ask(driver, method, params, limit).await?.map_err(failure)?,
  )
}

fn read<T: DeserializeOwned>(method: &str, answer: Value) -> Result<T, Failure> {
  serde_json::from_value(answer).map_err(|error| {
    Failure::other("The program that runs the apps gave an answer that EmuFleet cannot read.")
      .detail(format!("{method}: {error}"))
  })
}

pub async fn version(driver: &Driver) -> Result<String, Failure> {
  call(driver, "version", json!({}), QUICK).await
}

/// Start an app. Answers the number of its session. It has no time limit:
/// while there is no answer, the app can still come, and its data is in use.
pub async fn start(driver: &Driver, start: &Start) -> Result<String, Failure> {
  match driver.call("start", json!(start), None).await {
    Ok(answer) => read::<Started>("start", answer).map(|started| started.id),
    // The app was there and ended. The message has the stack trace.
    Err(CallError::Refused(refusal)) if refusal.kind == "ended" => {
      Err(crashed_at_start(&refusal.message))
    }
    Err(error) => Err(failure(error)),
  }
}

/// True when another session still has the data of the app. It is about to
/// end: BareAPK answers a stop before the disk has everything.
pub fn is_data_in_use(failure: &Failure) -> bool {
  failure.message.contains("in use by another session")
}

fn crashed_at_start(message: &str) -> Failure {
  Failure::new(
    FailureKind::Crashed,
    "The app stopped with an error while it started.",
  )
  .detail(message)
}

/// End an app. It has 3 seconds to save.
pub async fn stop(driver: &Driver, session: &str) -> Result<(), Failure> {
  call::<Value>(driver, "stop", json!({ "app": session }), QUICK)
    .await
    .map(drop)
}

/// Do an action of `docs/control.md`. A picture comes as `{"png": Base64}`.
pub async fn act(
  driver: &Driver,
  session: &str,
  action: &str,
  arguments: Value,
) -> Result<Value, Failure> {
  let params = json!({ "app": session, "action": action, "arguments": arguments });
  call(driver, "act", params, ACTION).await
}

async fn picture(
  driver: &Driver,
  session: &str,
  action: &str,
  arguments: Value,
) -> Result<Vec<u8>, Failure> {
  #[derive(Deserialize)]
  struct Picture {
    png: String,
  }
  let picture: Picture = read(action, act(driver, session, action, arguments).await?)?;
  STANDARD
    .decode(picture.png)
    .map_err(|error| Failure::other("The picture is damaged.").detail(error.to_string()))
}

pub async fn screenshot(driver: &Driver, session: &str) -> Result<Vec<u8>, Failure> {
  picture(driver, session, "screenshot", json!({})).await
}

pub async fn icon(driver: &Driver, session: &str) -> Result<Vec<u8>, Failure> {
  picture(driver, session, "icon", json!({ "size": ICON_PIXELS })).await
}

/// Bring the window of an app to the front. False when the system did not
/// allow it. `token` is the permission of a Wayland compositor.
pub async fn show_window(
  driver: &Driver,
  session: &str,
  token: Option<String>,
) -> Result<bool, Failure> {
  let mut arguments = json!({});
  if let Some(token) = token {
    arguments["activation_token"] = json!(token);
  }
  match act(driver, session, "show_window", arguments).await {
    Ok(_) => Ok(true),
    Err(failure) if failure.kind == FailureKind::Unsupported => Ok(false),
    Err(failure) => Err(failure),
  }
}

pub async fn set_theme(driver: &Driver, session: &str, dark: bool) -> Result<(), Failure> {
  act(driver, session, "set_theme", json!({ "dark": dark }))
    .await
    .map(drop)
}

pub async fn set_network(
  driver: &Driver,
  session: &str,
  online: bool,
  proxy: Option<&str>,
) -> Result<(), Failure> {
  let arguments = json!({ "online": online, "proxy": proxy });
  act(driver, session, "set_network", arguments)
    .await
    .map(drop)
}

/// What each version of BareAPK takes and does not show to an app yet, from the first one that shows a phone.
const OPEN: [(Version, &[&str]); 2] = [
  (
    [0, 1, 10],
    &[
      "sensors",
      "cameras",
      "codecs",
      "audio",
      "features",
      "apps",
      "clock",
      "graphics.vulkan",
      "contacts",
      "messages",
      "calls",
      "calendar",
    ],
  ),
  ([0, 2, 1], &[]),
];

type Version = [u64; 3];

/// What is open in this version. None: it shows no phone at all.
fn open_in(version: &str) -> Option<&'static [&'static str]> {
  let numbers: Vec<u64> = version
    .split(['.', '-'])
    .map_while(|part| part.parse().ok())
    .collect();
  OPEN
    .iter()
    .rev()
    .find(|(from, _)| numbers.as_slice() >= &from[..])
    .map(|(_, open)| *open)
}

/// True when `start` and `set_device` of this version take a phone.
pub fn takes_phones(version: &str) -> bool {
  open_in(version).is_some()
}

/// The paths of a phone that apps cannot see with this version.
pub fn unseen(version: &str) -> Vec<String> {
  match open_in(version) {
    Some(open) => open.iter().map(|path| (*path).to_string()).collect(),
    None => values::GROUPS.clone(),
  }
}

/// A phone as `start` takes it: without a text that is empty because the phone
/// has no such value, and without a picture for a camera that is not on the
/// disk any more. The camera would not open with that.
pub fn device(phone: &Object) -> Object {
  let mut device = phone.clone();
  let cameras = device.get_mut("cameras").and_then(Value::as_array_mut);
  for camera in cameras
    .into_iter()
    .flatten()
    .filter_map(Value::as_object_mut)
  {
    let view = camera.get("view").and_then(Value::as_str);
    if view.is_some_and(|view| !Path::new(view).is_file()) {
      log::warn!("the picture of a camera is gone, so the camera shows none");
      camera.remove("view");
    }
  }
  if values::get(&device, "sim.number").is_some_and(|number| number == "") {
    values::set(&mut device, "sim.number", Value::Null);
  }
  device
}

/// Give an open app what has changed on its phone. `null` takes a value back.
pub async fn set_device(driver: &Driver, session: &str, change: &Object) -> Result<(), Failure> {
  let change = device(change);
  if change.is_empty() {
    return Ok(());
  }
  act(driver, session, "set_device", json!({ "device": change }))
    .await
    .map(drop)
}

/// Say whether the other app of an `install_app` event is there now.
pub async fn answer_install(
  driver: &Driver,
  session: &str,
  number: u32,
  error: Option<&str>,
) -> Result<(), Failure> {
  let arguments = json!({ "number": number, "error": error });
  act(driver, session, "answer_install", arguments)
    .await
    .map(drop)
}

/// Read an app without starting it.
pub async fn inspect(driver: &Driver, files: &[PathBuf]) -> Result<Inspected, Failure> {
  let (apk, splits) = files
    .split_first()
    .ok_or_else(|| Failure::not_found("Choose an Android app."))?;
  let params = json!({ "apk": apk, "splits": splits, "icon_size": ICON_PIXELS });
  let read: Result<Inspected, Failure> = call(driver, "inspect", params, QUICK).await;
  read.map_err(|failure| match failure.kind {
    FailureKind::Other => Failure::new(
      FailureKind::NotAnApp,
      format!(
        "{} is not an Android app.",
        super::apk::file_name(Path::new(apk))
      ),
    )
    .detail(failure.message),
    _ => failure,
  })
}

/// Remove what BareAPK made out of the files of an app for faster starts.
/// `apk` is the base as [`start`] got it. It can be gone already.
pub async fn forget(driver: &Driver, apk: &Path) -> Result<(), Failure> {
  call::<Value>(driver, "forget", json!({ "apk": apk }), QUICK)
    .await
    .map(drop)
}

pub async fn platform(driver: &Driver, abi: Option<&str>) -> Result<Platform, Failure> {
  call(driver, "platform", with_abi(json!({}), abi), QUICK).await
}

/// Get the Android files, or those for another processor type. It takes
/// minutes, so it has no time limit: [`cancel_setup`] ends it.
pub async fn setup(
  driver: &Driver,
  abi: Option<&str>,
  progress: mpsc::UnboundedSender<Value>,
) -> Result<Platform, Failure> {
  let params = with_abi(json!({ "accept_license": true }), abi);
  let answer = driver.call("setup", params, Some(progress)).await;
  match answer {
    Ok(answer) => read("setup", answer),
    Err(CallError::Refused(refusal)) if refusal.kind == "ended" => {
      Err(Failure::cancelled("The download was stopped."))
    }
    Err(CallError::Refused(refusal)) if is_network(&refusal.message) => Err(
      Failure::new(
        FailureKind::Network,
        "The download from Google did not work. Check the internet connection and try again.",
      )
      .detail(refusal.message),
    ),
    Err(error) => Err(failure(error)),
  }
}

/// Setup has one kind for every fault, and only its words tell them apart.
fn is_network(message: &str) -> bool {
  ["cannot download", "Google answered", "the server answered"]
    .iter()
    .any(|words| message.contains(words))
}

/// Stop a setup. False when there was none to stop yet.
pub async fn cancel_setup(driver: &Driver) -> Result<bool, Failure> {
  #[derive(Deserialize)]
  struct Answer {
    cancelled: bool,
  }
  let answer: Answer = call(driver, "cancel_setup", json!({}), QUICK).await?;
  Ok(answer.cancelled)
}

fn with_abi(mut params: Value, abi: Option<&str>) -> Value {
  if let Some(abi) = abi {
    params["abi"] = json!(abi);
  }
  params
}

#[cfg(test)]
mod tests {
  use super::super::driver::Refusal;
  use super::*;

  fn refused(kind: &str, message: &str, abi: Option<&str>) -> Failure {
    failure(CallError::Refused(Refusal {
      kind: kind.into(),
      message: message.into(),
      abi: abi.map(str::to_string),
    }))
  }

  #[test]
  fn refusals_get_the_kind_that_the_interface_knows() {
    let missing = refused("missing_abi", "no libraries", Some("x86_64"));
    assert_eq!(missing.kind, FailureKind::MissingAbi);
    assert_eq!(missing.abi.as_deref(), Some("x86_64"));
    assert_eq!(
      refused("setup_needed", "run setup", None).kind,
      FailureKind::SetupNeeded
    );
    let full = refused(
      "internal",
      "cannot write `x`: No space left on device (os error 28)",
      None,
    );
    assert_eq!(full.kind, FailureKind::DiskSpace);
    assert_eq!(refused("new_kind", "?", None).kind, FailureKind::Other);
  }

  #[test]
  fn each_version_has_its_own_open_values() {
    let is_open = |version: &str, path: &str| unseen(version).iter().any(|open| open == path);
    assert!(!takes_phones("0.1.9") && is_open("0.1.9", "battery"));
    assert!(takes_phones("0.1.10") && !is_open("0.1.10", "battery"));
    assert!(is_open("0.2.0", "sensors") && !is_open("0.2.1", "sensors"));
    assert!(is_open("0.2.0", "features") && !is_open("0.3.0", "features"));
  }

  #[test]
  fn a_camera_opens_also_when_its_picture_is_gone() {
    let folder = tempfile::tempdir().expect("folder");
    let there = folder.path().join("code.png");
    std::fs::write(&there, "x").expect("write");
    let gone = folder.path().join("gone.png");
    let phone = json!({ "cameras": [
      { "facing": "back", "view": there },
      { "facing": "front", "view": gone },
    ]});
    let device = device(phone.as_object().expect("object"));
    assert_eq!(device["cameras"][0]["view"], json!(there));
    assert_eq!(device["cameras"][1], json!({ "facing": "front" }));
  }

  #[test]
  fn events_are_read_and_new_ones_are_skipped() {
    let event = |value| serde_json::from_value::<Event>(value).expect("event");
    assert_eq!(
      event(json!({ "event": "first_frame", "after_ms": 120 })),
      Event::FirstFrame
    );
    assert_eq!(
      event(json!({ "event": "ended", "reason": "crashed", "trace": "at x" })),
      Event::Ended(Ended::Crashed {
        trace: "at x".into()
      })
    );
    assert_eq!(
      event(json!({ "event": "ended", "reason": "finished", "code": 3 })),
      Event::Ended(Ended::Finished { code: 3 })
    );
    assert_eq!(
      event(json!({ "event": "open_url", "url": "https://example.com" })),
      Event::Other
    );
    assert_eq!(
      event(json!({ "event": "from_the_future", "x": 1 })),
      Event::Other
    );
  }

  #[test]
  fn a_start_says_only_what_is_set() {
    let start = Start {
      apk: "/a.apk".into(),
      profile: "p".into(),
      window: true,
      ..Start::default()
    };
    let value = json!(start.clone().theme(Theme::System));
    assert_eq!(value["follow_theme"], true);
    assert!(value.get("proxy").is_none() && value.get("shared_folder").is_none());
    let dark = json!(start.theme(Theme::Dark));
    assert_eq!(
      (&dark["dark"], &dark["follow_theme"]),
      (&json!(true), &json!(false))
    );
  }
}
