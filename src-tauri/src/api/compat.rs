//! Agent tools for Android apps that run as programs of this computer.
//!
//! Their names end in `computer_app`, because `list_apps` and its neighbors
//! are about the packages on an emulator. Each one calls what the Apps tab
//! calls, and `control_computer_app` passes the actions of BareAPK on.

use super::app::to_json;
use super::backend::{ApiError, Outcome};
use super::image;
use super::tools::{
  Effect, ParseError, Tool, args, invalid, object, require_absolute, require_text,
};
use crate::compat::engine;
use crate::compat::model::{Added, App, AppState, Network, Options, Target, Theme};
use serde::{Deserialize, Deserializer};
use serde_json::{Value, json};
use std::path::PathBuf;
use tauri::AppHandle;

pub const NAMES: &[&str] = &[
  "list_computer_apps",
  "set_up_computer_apps",
  "add_computer_app",
  "open_computer_app",
  "control_computer_app",
  "screenshot_computer_app",
  "update_computer_app",
  "duplicate_computer_app",
  "close_computer_app",
  "remove_computer_app",
];

/// The most files one app can have.
const MAX_FILES: usize = 200;

#[derive(Debug, Clone, PartialEq)]
pub enum CompatOp {
  List,
  SetUp(SetUpArgs),
  Add(AddArgs),
  Open(AppArgs),
  Control(ControlArgs),
  Screenshot(PictureArgs),
  Update(Box<UpdateArgs>),
  Duplicate(AppArgs),
  Close(AppArgs),
  Remove(AppArgs),
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct NoArgs {}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AppArgs {
  pub app_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SetUpArgs {
  /// The user accepted Google's Android SDK license.
  #[serde(default)]
  pub accept_license: bool,
  /// Stop the setup that runs instead.
  #[serde(default)]
  pub stop: bool,
  #[serde(default)]
  pub abi: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AddArgs {
  /// Absolute host paths of the files of one app.
  pub paths: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ControlArgs {
  pub app_id: String,
  pub action: String,
  #[serde(default)]
  pub arguments: Option<Value>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PictureArgs {
  pub app_id: String,
  /// Also write the PNG into this host folder.
  #[serde(default)]
  pub save_to_directory: Option<String>,
  #[serde(default)]
  pub max_width: Option<u32>,
  #[serde(default)]
  pub format: image::Format,
  #[serde(default)]
  pub quality: Option<u8>,
}

/// `null` clears a value, and a field that is not there leaves it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UpdateArgs {
  pub app_id: String,
  #[serde(default)]
  pub name: Option<String>,
  #[serde(default, deserialize_with = "present")]
  pub folder: Option<Option<String>>,
  #[serde(default, deserialize_with = "present")]
  pub device_id: Option<Option<String>>,
  #[serde(default)]
  pub theme: Option<Theme>,
  #[serde(default)]
  pub sound: Option<bool>,
  #[serde(default)]
  pub notifications: Option<bool>,
  #[serde(default)]
  pub microphone: Option<bool>,
  #[serde(default)]
  pub online: Option<bool>,
  #[serde(default, deserialize_with = "present")]
  pub route_id: Option<Option<String>>,
  #[serde(default)]
  pub adb: Option<bool>,
}

/// Tells `null` from a field that is not there.
fn present<'de, D: Deserializer<'de>>(value: D) -> Result<Option<Option<String>>, D::Error> {
  Option::deserialize(value).map(Some)
}

impl UpdateArgs {
  /// The options after this change. The device is an id already.
  fn apply(self, mut options: Options) -> Options {
    if let Some(folder) = self.folder {
      options.folder = folder;
    }
    if let Some(device) = self.device_id {
      options.target = match device {
        Some(device_id) => Target::Device { device_id },
        None => Target::Computer,
      };
    }
    options.theme = self.theme.unwrap_or(options.theme);
    options.sound = self.sound.unwrap_or(options.sound);
    options.notifications = self.notifications.unwrap_or(options.notifications);
    options.microphone = self.microphone.unwrap_or(options.microphone);
    options.adb = self.adb.unwrap_or(options.adb);
    match (self.online, self.route_id) {
      (Some(false), _) => options.network = Network::Off,
      (_, Some(Some(route_id))) => options.network = Network::Route { route_id },
      (Some(true), _) | (None, Some(None)) => options.network = Network::Computer,
      (None, None) => {}
    }
    options
  }
}

pub fn parse(name: &str, value: Value) -> Result<CompatOp, ParseError> {
  Ok(match name {
    "list_computer_apps" => {
      args::<NoArgs>(name, value)?;
      CompatOp::List
    }
    "set_up_computer_apps" => {
      let a: SetUpArgs = args(name, value)?;
      if !a.accept_license && !a.stop {
        return Err(invalid(
          "accept_license must be true. Ask the user to accept Google's Android SDK license first.",
        ));
      }
      CompatOp::SetUp(a)
    }
    "add_computer_app" => {
      let a: AddArgs = args(name, value)?;
      if a.paths.is_empty() || a.paths.len() > MAX_FILES {
        return Err(invalid(format!("paths needs 1 to {MAX_FILES} files.")));
      }
      for path in &a.paths {
        require_absolute("paths", path)?;
      }
      CompatOp::Add(a)
    }
    "open_computer_app" => CompatOp::Open(args(name, value)?),
    "control_computer_app" => {
      let a: ControlArgs = args(name, value)?;
      require_text("action", &a.action)?;
      if a.action == "screenshot" {
        // That one can scale the picture and save it.
        return Err(invalid("Call screenshot_computer_app for a picture."));
      }
      if a.arguments.as_ref().is_some_and(|value| !value.is_object()) {
        return Err(invalid("arguments must be an object."));
      }
      CompatOp::Control(a)
    }
    "screenshot_computer_app" => {
      let a: PictureArgs = args(name, value)?;
      if let Some(folder) = &a.save_to_directory {
        require_absolute("save_to_directory", folder)?;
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
      CompatOp::Screenshot(a)
    }
    "update_computer_app" => {
      let a: UpdateArgs = args(name, value)?;
      if let Some(Some(folder)) = &a.folder {
        require_absolute("folder", folder)?;
      }
      if a.online == Some(false) && matches!(a.route_id, Some(Some(_))) {
        return Err(invalid("An app that is offline cannot use a route."));
      }
      CompatOp::Update(Box::new(a))
    }
    "duplicate_computer_app" => CompatOp::Duplicate(args(name, value)?),
    "close_computer_app" => CompatOp::Close(args(name, value)?),
    "remove_computer_app" => CompatOp::Remove(args(name, value)?),
    other => return Err(ParseError::UnknownTool(other.to_string())),
  })
}

fn app_id() -> Value {
  json!({
    "type": "string",
    "description": "App id from list_computer_apps, or the app's exact name or package name when only one app has it.",
  })
}

fn app_only() -> Value {
  object(json!({ "app_id": app_id() }), &["app_id"])
}

pub fn tools() -> Vec<Tool> {
  vec![
    Tool {
      name: "list_computer_apps",
      title: "List apps on this computer",
      description: "List the Android apps that run as programs of this computer, without an emulator: id, name, package, version, state, options and the last failure. ready is false until set_up_computer_apps has run. list_apps lists the packages on an emulator instead.",
      effect: Effect::ReadOnly,
      idempotent: true,
      input_schema: object(json!({}), &[]),
    },
    Tool {
      name: "set_up_computer_apps",
      title: "Set up apps on this computer",
      description: "Download what Android apps need to run on this computer, about 700 MB from Google, once. Returns at once. Call list_computer_apps until ready is true. An app that failed with missing_abi needs one more download: pass its abi.",
      effect: Effect::Write,
      idempotent: true,
      input_schema: object(
        json!({
          "accept_license": { "type": "boolean", "description": "true when the user has accepted Google's Android SDK license, https://developer.android.com/studio/terms." },
          "abi": { "type": "string", "description": "A processor type, such as x86_64, that an app needs." },
          "stop": { "type": "boolean", "description": "Stop the setup that runs. The next one goes on with the download." },
        }),
        &[],
      ),
    },
    Tool {
      name: "add_computer_app",
      title: "Add app to this computer",
      description: "Add an Android app to this computer from an APK, a base APK with its splits, or an .apks, .xapk or .apkm archive. The files are copied. A newer version, or another build of the same version, updates the app and keeps its data. outcome is added, updated or exists. The app runs only when it is opened. While ready is false, call set_up_computer_apps after the user has accepted the license.",
      effect: Effect::Write,
      idempotent: true,
      input_schema: object(
        json!({
          "paths": { "type": "array", "items": { "type": "string" }, "minItems": 1, "maxItems": MAX_FILES, "description": "Absolute host paths of the files of one app." },
        }),
        &["paths"],
      ),
    },
    Tool {
      name: "open_computer_app",
      title: "Open app on this computer",
      description: "Open an app in a window of this computer, or bring its window to the front. Returns when the app is on the screen, or fails with the reason.",
      effect: Effect::Write,
      idempotent: true,
      input_schema: app_only(),
    },
    Tool {
      name: "control_computer_app",
      title: "Control app on this computer",
      description: "Do one action in an open app. Read the screen: view_tree, find {selector}, wait_for {selector, timeout_ms}, wait_for_idle. Use it: tap {selector}, long_press {selector}, type_text {text, selector}, press_key {key: back, home, enter}, swipe {from: [x, y], to: [x, y]}, scroll {x, y, dx, dy}, tap_at {x, y}, pinch. Send something: open_url {url}, send_intent, set_clipboard {text}, open_shortcut {id}, tap_notification {id}. Change the device: rotate {orientation}, set_locale {locale}, set_location, set_battery, set_permission. Look inside: notifications, shortcuts, logs {level, limit}, info, stats, shell {command}. A selector is text=Save, text~=save, id=save, desc=Back, hint=Search or class=Button, joined with &. Points are pixels of a full-size screenshot. https://bareapk.com/docs/control has all actions.",
      effect: Effect::Destructive,
      idempotent: false,
      input_schema: object(
        json!({
          "app_id": app_id(),
          "action": { "type": "string", "description": "Name of the action, such as tap." },
          "arguments": { "type": "object", "description": "Arguments of the action, such as {\"selector\": \"text=Save\"}." },
        }),
        &["app_id", "action"],
      ),
    },
    Tool {
      name: "screenshot_computer_app",
      title: "Take screenshot of app on this computer",
      description: "Take a picture of an open app. For an agent, max_width 720 and format jpeg make a much smaller reply.",
      effect: Effect::ReadOnly,
      idempotent: true,
      input_schema: object(
        json!({
          "app_id": app_id(),
          "save_to_directory": { "type": "string", "description": "Also save the full-size PNG into this absolute host folder. Never overwrites a file." },
          "max_width": { "type": "integer", "minimum": image::MIN_WIDTH, "description": "Scale the picture down to this width in pixels." },
          "format": { "type": "string", "enum": ["png", "jpeg"], "description": "Default png." },
          "quality": { "type": "integer", "minimum": 1, "maximum": 100, "description": "JPEG quality. Default 80." },
        }),
        &["app_id"],
      ),
    },
    Tool {
      name: "update_computer_app",
      title: "Change app on this computer",
      description: "Rename an app or change how it runs. Only the given fields change. Theme and network change an open app at once. Other changes wait for its next start, and needsRestart is true until then.",
      effect: Effect::Write,
      idempotent: true,
      input_schema: object(
        json!({
          "app_id": app_id(),
          "name": { "type": "string", "description": "A name to show. An empty one brings the app's own name back." },
          "folder": { "type": ["string", "null"], "description": "Absolute path of a folder of this computer. The app sees it as /sdcard/Computer. null shares none." },
          "device_id": { "type": ["string", "null"], "description": "Open the app on this emulator, by its id from list_devices or its name. null opens it on this computer." },
          "theme": { "type": "string", "enum": ["system", "light", "dark"] },
          "sound": { "type": "boolean" },
          "notifications": { "type": "boolean", "description": "Show the app's notifications as notifications of this computer." },
          "microphone": { "type": "boolean", "description": "Let the app hear the microphone of this computer." },
          "online": { "type": "boolean", "description": "false takes the app off the network." },
          "route_id": { "type": ["string", "null"], "description": "Send the app's traffic through this route from list_routes. null sends it direct." },
          "adb": { "type": "boolean", "description": "Let adb, Appium and Android Studio on this computer connect to the app. The answer has the address in adbAddress. It stays the same, and works while the app is open." },
        }),
        &["app_id"],
      ),
    },
    Tool {
      name: "duplicate_computer_app",
      title: "Duplicate app on this computer",
      description: "Make a second entry of an app with data of its own, for a second account. Both can be open at the same time. Returns the new app.",
      effect: Effect::Write,
      idempotent: false,
      input_schema: app_only(),
    },
    Tool {
      name: "close_computer_app",
      title: "Close app on this computer",
      description: "Close an app. It has 3 seconds to save its data. Returns when it is closed.",
      effect: Effect::Write,
      idempotent: true,
      input_schema: app_only(),
    },
    Tool {
      name: "remove_computer_app",
      title: "Remove app from this computer",
      description: "Remove an app from EmuFleet and delete all its data. This cannot be undone. Other entries of the same app stay.",
      effect: Effect::Destructive,
      idempotent: true,
      input_schema: app_only(),
    },
  ]
}

/// Find an app by id, then by name in any case, then by package.
fn find(apps: &[App], key: &str) -> Result<App, ApiError> {
  if let Some(app) = apps.iter().find(|app| app.id == key) {
    return Ok(app.clone());
  }
  let named: Vec<&App> = apps
    .iter()
    .filter(|app| app.name.eq_ignore_ascii_case(key))
    .collect();
  let packaged = || apps.iter().filter(|app| app.package == key).collect();
  let found: Vec<&App> = if named.is_empty() { packaged() } else { named };
  match found.as_slice() {
    [one] => Ok((*one).clone()),
    [] => Err(ApiError::not_found(format!(
      "No app on this computer has the id or name {key:?}. Call list_computer_apps."
    ))),
    more => Err(ApiError::invalid(format!(
      "{} apps match {key:?}. Use the app id from list_computer_apps.",
      more.len()
    ))),
  }
}

async fn app(key: &str) -> Result<App, ApiError> {
  let apps = engine().apps().await.map_err(ApiError::from_command)?;
  find(&apps, key)
}

async fn open_app(key: &str) -> Result<App, ApiError> {
  let app = app(key).await?;
  if app.state != AppState::Running {
    return Err(ApiError::conflict(format!(
      "{} is not open. Call open_computer_app first.",
      app.name
    )));
  }
  Ok(app)
}

/// An app without its picture, which is long and says nothing to an agent.
fn plain(app: App) -> Value {
  let mut value = json!(app);
  if let Some(fields) = value.as_object_mut() {
    fields.remove("icon");
  }
  value
}

pub async fn run(handle: &AppHandle, op: CompatOp) -> Result<Outcome, ApiError> {
  let engine = engine();
  match op {
    CompatOp::List => {
      let status = engine.status().await;
      let apps = engine.apps().await.map_err(ApiError::from_command)?;
      to_json(json!({
        "ready": status.ready,
        "setup": status.setup,
        "apps": apps.into_iter().map(plain).collect::<Vec<_>>(),
      }))
    }
    CompatOp::SetUp(a) if a.stop => {
      engine.cancel_setup();
      to_json(json!({ "stopped": true }))
    }
    CompatOp::SetUp(a) => {
      engine
        .start_setup(a.accept_license, a.abi)
        .map_err(ApiError::from_command)?;
      to_json(json!({ "started": true }))
    }
    CompatOp::Add(a) => {
      let Added { app, outcome } = engine
        .add(a.paths.into_iter().map(PathBuf::from).collect(), false)
        .await
        .map_err(ApiError::from_command)?;
      to_json(json!({ "app": plain(app), "outcome": outcome }))
    }
    CompatOp::Open(a) => {
      let id = app(&a.app_id).await?.id;
      engine.open(&id).await.map_err(ApiError::from_command)?;
      to_json(plain(engine.app(&id).map_err(ApiError::from_command)?))
    }
    CompatOp::Control(a) => {
      let id = open_app(&a.app_id).await?.id;
      let arguments = a.arguments.unwrap_or_else(|| json!({}));
      let answer = engine
        .act(&id, &a.action, arguments)
        .await
        .map_err(ApiError::from_command)?;
      // An action that makes a picture answers with it.
      match answer.get("png").and_then(Value::as_str) {
        Some(png) => Ok(Outcome::Image {
          base64: png.to_string(),
          mime: image::Format::Png.mime(),
          details: json!({ "app_id": id }),
        }),
        None => to_json(answer),
      }
    }
    CompatOp::Screenshot(a) => screenshot(a).await,
    CompatOp::Update(a) => {
      let app = app(&a.app_id).await?;
      let mut a = *a;
      if let Some(Some(key)) = &a.device_id {
        a.device_id = Some(Some(super::app::device(handle, key)?.id));
      }
      if let Some(name) = &a.name {
        engine
          .rename(&app.id, name)
          .await
          .map_err(ApiError::from_command)?;
      }
      let options = a.apply(app.options.clone());
      if options != app.options {
        engine
          .set_options(&app.id, options)
          .await
          .map_err(ApiError::from_command)?;
      }
      to_json(plain(engine.app(&app.id).map_err(ApiError::from_command)?))
    }
    CompatOp::Duplicate(a) => {
      let id = app(&a.app_id).await?.id;
      to_json(plain(
        engine
          .duplicate(&id)
          .await
          .map_err(ApiError::from_command)?,
      ))
    }
    CompatOp::Close(a) => {
      let id = app(&a.app_id).await?.id;
      engine.close(&id).await.map_err(ApiError::from_command)?;
      to_json(json!({ "app_id": id, "closed": true }))
    }
    CompatOp::Remove(a) => {
      let id = app(&a.app_id).await?.id;
      engine.remove(&id).await.map_err(ApiError::from_command)?;
      to_json(json!({ "app_id": id, "removed": true }))
    }
  }
}

async fn screenshot(a: PictureArgs) -> Result<Outcome, ApiError> {
  let engine = engine();
  let id = open_app(&a.app_id).await?.id;
  let png = engine.picture(&id).await.map_err(ApiError::from_command)?;
  let path = match a.save_to_directory {
    Some(folder) => Some(
      engine
        .save_picture(&id, png.clone(), PathBuf::from(folder))
        .await
        .map_err(ApiError::from_command)?,
    ),
    None => None,
  };
  let quality = a.quality.unwrap_or(image::DEFAULT_QUALITY);
  let fitted = image::fit(&png, a.max_width, a.format, quality).map_err(ApiError::failed)?;
  let size = crate::capture::screenshot::png_size(&png);
  Ok(Outcome::Image {
    base64: fitted.base64,
    mime: fitted.mime,
    details: json!({
      "app_id": id,
      "width": fitted.width,
      "height": fitted.height,
      "screen_width": size.map(|(width, _)| width),
      "screen_height": size.map(|(_, height)| height),
      "bytes": fitted.bytes,
      "path": path,
    }),
  })
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn every_name_has_a_tool() {
    let names: Vec<&str> = tools().iter().map(|tool| tool.name).collect();
    assert_eq!(names, NAMES);
  }

  fn update(value: Value) -> UpdateArgs {
    match parse("update_computer_app", value) {
      Ok(CompatOp::Update(a)) => *a,
      other => panic!("{other:?}"),
    }
  }

  #[test]
  fn an_update_changes_only_what_it_names() {
    let before = Options {
      folder: Some("/shared".into()),
      sound: false,
      ..Options::default()
    };
    let same = update(json!({ "app_id": "x" })).apply(before.clone());
    assert_eq!(same, before);
    let cleared = update(json!({ "app_id": "x", "folder": null, "theme": "dark" }));
    let after = cleared.apply(before.clone());
    assert_eq!(
      (after.folder, after.theme, after.sound),
      (None, Theme::Dark, false)
    );
    let adb = |value: Value| update(value).apply(before.clone()).adb;
    assert!(adb(json!({ "app_id": "x", "adb": true })));
    assert!(!adb(json!({ "app_id": "x" })));
    let network = |value: Value| update(value).apply(before.clone()).network;
    assert_eq!(
      network(json!({ "app_id": "x", "online": false })),
      Network::Off
    );
    assert_eq!(
      network(json!({ "app_id": "x", "route_id": "r" })),
      Network::Route {
        route_id: "r".into()
      }
    );
    let direct = update(json!({ "app_id": "x", "route_id": null }));
    let routed = Options {
      network: Network::Route {
        route_id: "r".into(),
      },
      ..before
    };
    assert_eq!(direct.apply(routed).network, Network::Computer);
    let both = json!({ "app_id": "x", "online": false, "route_id": "r" });
    assert!(parse("update_computer_app", both).is_err());
  }

  #[test]
  fn paths_license_and_actions_are_checked() {
    let refused = |name: &str, value: Value| assert!(parse(name, value).is_err(), "{name}");
    refused("add_computer_app", json!({ "paths": [] }));
    refused("add_computer_app", json!({ "paths": ["a.apk"] }));
    refused("set_up_computer_apps", json!({ "accept_license": false }));
    refused(
      "control_computer_app",
      json!({ "app_id": "x", "action": "" }),
    );
    refused(
      "control_computer_app",
      json!({ "app_id": "x", "action": "screenshot" }),
    );
    refused(
      "control_computer_app",
      json!({ "app_id": "x", "action": "tap", "arguments": "text=Save" }),
    );
    refused(
      "screenshot_computer_app",
      json!({ "app_id": "x", "save_to_directory": "shots" }),
    );
    refused(
      "screenshot_computer_app",
      json!({ "app_id": "x", "max_width": 1 }),
    );
  }

  #[test]
  fn a_setup_can_be_stopped_without_a_word_about_the_license() {
    let stop = parse("set_up_computer_apps", json!({ "stop": true }));
    assert!(matches!(stop, Ok(CompatOp::SetUp(a)) if a.stop));
    assert!(parse("set_up_computer_apps", json!({})).is_err());
  }

  #[test]
  fn an_app_is_found_by_id_name_or_package() {
    let app = |id: &str, name: &str| App {
      id: id.into(),
      name: name.into(),
      package: "org.notes".into(),
      version: "1".into(),
      version_code: 1,
      icon: Some("data:".into()),
      added_at: 0,
      last_opened_at: None,
      state: AppState::Stopped,
      setting_up: false,
      options: Options::default(),
      adb_address: None,
      needs_restart: false,
      size_bytes: None,
      failure: None,
    };
    let apps = [app("a", "Notes"), app("b", "Notes 2")];
    assert_eq!(find(&apps, "b").expect("id").id, "b");
    assert_eq!(find(&apps, "notes").expect("name").id, "a");
    assert_eq!(find(&apps, "org.notes").expect_err("two").status, 400);
    assert_eq!(find(&apps[..1], "org.notes").expect("package").id, "a");
    assert_eq!(find(&apps, "mail").expect_err("none").status, 404);
    assert!(plain(app("a", "Notes")).get("icon").is_none());
  }
}
