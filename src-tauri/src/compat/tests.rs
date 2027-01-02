//! The engine against a fake `bareapk driver`.
//!
//! The fake is this test program itself: [`fake_driver`] is an ignored test
//! that the engine starts as its driver. It answers from the file `plan` in
//! the data folder, and does what the action `fake` tells it.

use super::apk::testing;
use super::engine::Engine;
use super::files::Folders;
use super::host::{Change, Host};
use super::model::{App, AppState, Failure, FailureKind, Options, Outcome, Setup, Stage, Theme};
use super::program::{Program, Programs};
use crate::phones::{self, model::Route};
use serde_json::{Value, json};
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

const WAIT: Duration = Duration::from_secs(20);

// ---------------------------------------------------------------------------
// The fake
// ---------------------------------------------------------------------------

fn say(line: &Value) {
  let mut out = std::io::stdout().lock();
  writeln!(out, "{line}")
    .and_then(|()| out.flush())
    .expect("say");
}

fn png() -> String {
  use base64::Engine as _;
  base64::engine::general_purpose::STANDARD.encode(b"\x89PNG\r\n\x1a\nfake")
}

/// What the fake does is in its file `plan`, as words.
struct Fake {
  data: PathBuf,
  sessions: AtomicU64,
  setup: Mutex<Option<Value>>,
}

/// The processor types that an APK has libraries for. A test can remove the app
/// while the fake is about to read it.
fn processors_of(apk: &str) -> Vec<String> {
  let Ok(file) = std::fs::File::open(apk) else {
    return Vec::new();
  };
  let archive = zip::ZipArchive::new(file).expect("zip");
  let names = archive.file_names().filter_map(Result::ok);
  let mut all: Vec<String> = names
    .filter_map(|name| Some(name.strip_prefix("lib/")?.split_once('/')?.0.to_string()))
    .collect();
  all.sort();
  all.dedup();
  all
}

impl Fake {
  /// Add a line to a file of the data folder.
  fn write_down(&self, name: &str, line: &str) {
    let file = std::fs::OpenOptions::new()
      .create(true)
      .append(true)
      .open(self.data.join(name));
    writeln!(file.expect("file"), "{line}").expect("write");
  }

  fn plan(&self, word: &str) -> bool {
    std::fs::read_to_string(self.data.join("plan")).is_ok_and(|plan| plan.contains(word))
  }

  /// The processor types that a setup has brought.
  fn got(&self) -> Option<Vec<String>> {
    let text = std::fs::read(self.data.join("got")).ok()?;
    serde_json::from_slice(&text).ok()
  }

  fn platform(&self, abi: Option<&str>) -> Value {
    let abis = match self.got() {
      Some(abis) => abis,
      None if self.plan("no platform") => Vec::new(),
      None => vec!["arm64-v8a".to_string()],
    };
    let installed = !abis.is_empty() && abi.is_none_or(|abi| abis.iter().any(|a| a == abi));
    let has_part = self.data.join("part").exists();
    let part = if self.plan("new part") && !has_part {
      5
    } else {
      0
    };
    let size = if installed { part } else { 1000 };
    json!({
      "installed": installed,
      "api": 34,
      "abis": abis,
      "download_size": size,
      "browser": self.browser(),
    })
  }

  /// `no browser` is a computer without one, `no build` one that Google makes
  /// none for, and `old browser` one with that of an earlier setup.
  fn browser(&self) -> Value {
    let has_new = self.data.join("browser").exists();
    let is_missing = self.plan("no browser") && !has_new;
    let reason = match (is_missing, self.plan("no build")) {
      (false, _) if self.plan("old browser") && !has_new => json!("outdated"),
      (false, _) => Value::Null,
      (true, true) => json!("unsupported"),
      (true, false) => json!("missing"),
    };
    let size = (reason == "missing").then_some(200);
    json!({ "installed": !is_missing, "reason": reason, "download_size": size, "terms": "https://terms" })
  }

  fn set_up(&self, abi: Option<&str>) -> Value {
    if !self.plan("browser fails") {
      std::fs::write(self.data.join("browser"), "").expect("browser");
    }
    if !self.plan("part fails") {
      std::fs::write(self.data.join("part"), "").expect("part");
    }
    let mut abis = self.got().unwrap_or_else(|| vec!["arm64-v8a".to_string()]);
    let news = abi.filter(|abi| !self.plan("only arm") && !abis.iter().any(|a| a == abi));
    abis.extend(news.map(str::to_string));
    std::fs::write(self.data.join("got"), json!(abis).to_string()).expect("got");
    json!({ "installed": true, "api": 34, "abis": abis, "browser": self.browser() })
  }

  /// `hold <method>` keeps an answer back until the word is gone, and `hold
  /// libraries` that of a setup for one more processor type.
  fn is_held(&self, request: &Value) -> bool {
    let method = request["method"].as_str().expect("method");
    let is_libraries = method == "setup" && request["params"]["abi"].is_string();
    self.plan(&format!("hold {method}")) || is_libraries && self.plan("hold libraries")
  }

  fn answer(&self, request: &Value) {
    let (id, params) = (&request["id"], &request["params"]);
    let method = request["method"].as_str().expect("method");
    // A program reads the file when it is asked, not when it answers.
    let apk = params["apk"].as_str().filter(|_| method == "inspect");
    let facts = apk.map(|apk| super::apk::read(&[apk.into()]));
    let code = apk.map(processors_of);
    let abi = params["abi"].as_str();
    while self.is_held(request) {
      std::thread::sleep(Duration::from_millis(5));
    }
    let good = |result: Value| say(&json!({ "id": id, "result": result }));
    let bad = |kind: &str, message: &str| {
      say(
        &json!({ "id": id, "error": { "kind": kind, "message": message, "abi": "armeabi-v7a" } }),
      );
    };
    let event = |app: &str, event: Value| say(&json!({ "app": app, "event": event }));
    match method {
      "version" => good(json!("0.1.10")),
      "inspect" if self.plan("no inspect") => bad("not_found", "there is no method like this"),
      "inspect" => match facts.expect("apk") {
        Ok(facts) => good(json!({
          "package": facts.package,
          "label": if self.plan("real name") { "Real Name".to_string() } else { facts.label },
          "version_name": "1.5",
          "abis": code,
          "version_code": if self.plan("newer") { 99 } else { facts.version_code },
          "icon": self.plan("icon").then(png),
          "signers": [if self.plan("other maker") { "bb" } else { "aa" }],
          "lineage": if self.plan("new key of the maker") { json!(["aa"]) } else { json!([]) },
        })),
        Err(failure) => bad("invalid_request", &failure.message),
      },
      "platform" => good(self.platform(abi)),
      "setup" if self.plan("no network") => bad(
        "internal",
        "cannot download https://dl.google.com/list.xml: no route to host",
      ),
      "setup" if self.plan("refused") => {
        bad(
          "internal",
          "Google answered 404 for https://dl.google.com/list.xml",
        );
      }
      "setup" => {
        for step in [
          json!({ "event": "waiting" }),
          json!({ "event": "download", "done": 500, "total": 1000 }),
          json!({ "event": "unpack", "name": "a", "done": 1, "total": 1 }),
        ] {
          say(&json!({ "request": id, "event": step }));
        }
        if self.plan("browser fails") {
          let words = "cannot download https://storage.googleapis.com/chrome.zip: no route to host";
          let end = json!({ "event": "finished", "warning": words });
          say(&json!({ "request": id, "event": end }));
        }
        if self.plan("slow setup") {
          *self.setup.lock().expect("setup") = Some(id.clone());
        } else {
          good(self.set_up(abi));
        }
      }
      "cancel_setup" => {
        let running = self.setup.lock().expect("setup").take();
        good(json!({ "cancelled": running.is_some() }));
        if let Some(setup) = running {
          let ended = json!({ "kind": "ended", "message": "stopped by the caller" });
          say(&json!({ "id": setup, "error": ended }));
        }
      }
      "start" if self.plan("data in use") => bad(
        "invalid_request",
        "this profile is in use by another session",
      ),
      "start" if self.plan("missing abi") => bad("missing_abi", "no libraries for armeabi-v7a"),
      "start" if self.plan("no start") => {
        bad("ended", "the app has crashed:\njava.lang.Error: early");
      }
      "start" => {
        let app = (self.sessions.fetch_add(1, Ordering::SeqCst) + 1).to_string();
        // Events can be faster than the answer.
        event(&app, json!({ "event": "started", "package": "x" }));
        if !self.plan("late picture") {
          event(&app, json!({ "event": "first_frame", "after_ms": 9 }));
        }
        good(json!({ "id": app, "package": "x" }));
      }
      "forget" => good(json!({ "forgotten": true })),
      "stop" => {
        let app = params["app"].as_str().expect("app");
        event(app, json!({ "event": "ended", "reason": "stopped" }));
        good(Value::Null);
      }
      "act" => {
        let (app, arguments) = (params["app"].as_str().expect("app"), &params["arguments"]);
        match params["action"].as_str().expect("action") {
          "fake" => event(app, arguments.clone()),
          "die" => std::process::exit(3),
          "show_window" if self.plan("no focus") => {
            return bad(
              "unsupported",
              "the system did not give the window the focus",
            );
          }
          "screenshot" | "icon" => return good(json!({ "png": png() })),
          _ => {}
        }
        good(json!({ "ok": true }));
      }
      _ => bad("not_found", "there is no method like this"),
    }
  }
}

/// Not a test: the program that the engine starts in place of BareAPK.
#[test]
#[ignore = "the fake driver of the other tests"]
fn fake_driver() {
  let arguments: Vec<String> = std::env::args().collect();
  let Some(at) = arguments.iter().position(|a| a == "--data") else {
    return;
  };
  let data = PathBuf::from(&arguments[at + 1]);
  let is_preparing = arguments.iter().any(|a| a == "prepare");
  let fake = Arc::new(Fake {
    data,
    sessions: AtomicU64::new(0),
    setup: Mutex::default(),
  });
  if is_preparing {
    let file = arguments.last().expect("file");
    let left = std::env::temp_dir().join("bareapk-profile");
    std::fs::write(&left, "data of the run").expect("temp");
    fake.write_down("temp", left.to_str().expect("path"));
    fake.write_down("preparing", file);
    while fake.plan("slow prepare") {
      std::thread::sleep(Duration::from_millis(5));
    }
    fake.write_down("prepared", file);
    return;
  }
  for line in std::io::stdin().lock().lines() {
    let request: Value = serde_json::from_str(&line.expect("line")).expect("request");
    fake.write_down("seen", &request.to_string());
    // Only a held answer needs a thread. The others keep their order.
    if fake.is_held(&request) {
      let fake = fake.clone();
      std::thread::spawn(move || fake.answer(&request));
    } else {
      fake.answer(&request);
    }
  }
  // The end of the input: a real driver ends its apps now.
  std::fs::write(fake.data.join("finished"), "").expect("finished");
  std::process::exit(0);
}

// ---------------------------------------------------------------------------
// The bench
// ---------------------------------------------------------------------------

#[derive(Default)]
struct Ears {
  heard: Mutex<Vec<Change>>,
}

impl Host for Ears {
  fn tell(&self, change: Change) {
    self.heard.lock().expect("ears").push(change);
  }
}

struct Bench {
  folder: tempfile::TempDir,
  engine: Arc<Engine>,
  ears: Arc<Ears>,
}

fn fake_program() -> Program {
  Program {
    path: std::env::current_exe().expect("exe"),
    version: "0.1.10".to_string(),
    arguments: [
      "compat::tests::fake_driver",
      "--exact",
      "--ignored",
      "--nocapture",
      "--",
    ]
    .map(str::to_string)
    .to_vec(),
  }
}

impl Bench {
  fn new() -> Self {
    Self::with(Programs::Fixed(fake_program()))
  }

  fn with(programs: Programs) -> Self {
    let folder = tempfile::tempdir().expect("folder");
    let engine = Engine::new(Folders::new(folder.path().join("compat")), programs);
    let ears = Arc::new(Ears::default());
    engine.bind(ears.clone());
    Self {
      folder,
      engine,
      ears,
    }
  }

  /// EmuFleet quits and starts again on the same data.
  fn again(self) -> Self {
    self.engine.shut_down();
    // The empty bench that stays behind has nothing to end.
    let folder = tempfile::tempdir().expect("folder");
    let engine = Engine::new(
      Folders::new(folder.path().join("compat")),
      Programs::Managed(folder.path().join("none")),
    );
    let mut old = self;
    let folder = std::mem::replace(&mut old.folder, folder);
    old.engine = engine;
    let data = folder.path().join("compat");
    let next = Engine::new(Folders::new(data), Programs::Fixed(fake_program()));
    let ears = Arc::new(Ears::default());
    next.bind(ears.clone());
    Self {
      folder,
      engine: next,
      ears,
    }
  }

  fn data(&self) -> PathBuf {
    self.folder.path().join("compat")
  }

  /// Data that a person would miss.
  fn save_something(&self, app: &App) -> PathBuf {
    let file = self.profile(app).join("messages");
    std::fs::create_dir_all(self.profile(app)).expect("profile");
    std::fs::write(&file, "Dear all").expect("data");
    file
  }

  /// Time for work in the background that must not happen.
  async fn wait_a_moment(&self) {
    tokio::time::sleep(Duration::from_millis(1500)).await;
  }

  async fn asked(&self, method: &str) {
    let deadline = std::time::Instant::now() + WAIT;
    while self.seen(method).is_empty() {
      assert!(std::time::Instant::now() < deadline, "no {method}");
      tokio::time::sleep(Duration::from_millis(5)).await;
    }
  }

  /// Tell the fake what to do from now on.
  fn plan(&self, words: &str) {
    let data = self.folder.path().join("compat");
    std::fs::create_dir_all(&data).expect("data");
    std::fs::write(data.join("plan"), words).expect("plan");
  }

  /// The requests that the fake got for a method.
  fn seen(&self, method: &str) -> Vec<Value> {
    std::fs::read_to_string(self.folder.path().join("compat").join("seen"))
      .unwrap_or_default()
      .lines()
      .map(|line| serde_json::from_str::<Value>(line).expect("seen"))
      .filter(|request| request["method"] == method)
      .map(|request| request["params"].clone())
      .collect()
  }

  fn apk(&self) -> PathBuf {
    testing::apk(&self.folder.path().join("notes.apk"))
  }

  async fn added(&self) -> App {
    let added = self
      .engine
      .add(vec![self.apk()], false, None)
      .await
      .expect("add");
    assert_eq!(added.outcome, Outcome::Added);
    added.app
  }

  async fn fake(&self, id: &str, action: &str, arguments: Value) {
    let _ = self.engine.act(id, action, arguments).await;
  }

  async fn until(&self, id: &str, what: &str, is_it: impl Fn(&App) -> bool) -> App {
    let deadline = std::time::Instant::now() + WAIT;
    loop {
      let app = self.engine.app(id).expect("app");
      if is_it(&app) {
        return app;
      }
      assert!(std::time::Instant::now() < deadline, "{what}: {app:?}");
      tokio::time::sleep(Duration::from_millis(10)).await;
    }
  }

  /// The states that the windows heard for an entry, without repeats.
  fn states(&self, id: &str) -> Vec<AppState> {
    let mut states: Vec<AppState> = self
      .ears
      .heard
      .lock()
      .expect("ears")
      .iter()
      .filter_map(|change| match change {
        Change::App(app) if app.id == id => Some(app.state),
        _ => None,
      })
      .collect();
    states.dedup();
    states
  }

  fn setups(&self) -> Vec<Setup> {
    let heard = self.ears.heard.lock().expect("ears");
    heard
      .iter()
      .filter_map(|change| match change {
        Change::Setup(setup) => Some(setup.clone()),
        _ => None,
      })
      .collect()
  }

  async fn setup_ends(&self) -> Setup {
    let deadline = std::time::Instant::now() + WAIT;
    loop {
      match self.setups().pop() {
        Some(setup) if !matches!(setup, Setup::Running { .. }) => return setup,
        last => assert!(std::time::Instant::now() < deadline, "{last:?}"),
      }
      tokio::time::sleep(Duration::from_millis(10)).await;
    }
  }

  fn profile(&self, app: &App) -> PathBuf {
    self
      .folder
      .path()
      .join("compat")
      .join("profiles")
      .join(&app.package)
      .join(&app.id)
  }
}

impl Drop for Bench {
  fn drop(&mut self) {
    self.engine.shut_down();
  }
}

fn exists(path: &Path) -> bool {
  std::fs::symlink_metadata(path).is_ok()
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[tokio::test]
async fn an_app_opens_closes_and_opens_again() {
  let bench = Bench::new();
  let app = bench.added().await;
  assert_eq!(
    (app.name.as_str(), app.version.as_str()),
    ("Label Probe", "1.5")
  );
  assert_eq!(app.icon, None);
  bench.engine.open(&app.id).await.expect("open");
  let open = bench.engine.app(&app.id).expect("app");
  assert_eq!(open.state, AppState::Running);
  assert!(open.last_opened_at.is_some());

  // The file has no picture, so the app draws it.
  let drawn = bench
    .until(&app.id, "picture", |app| app.icon.is_some())
    .await;
  assert!(
    drawn
      .icon
      .is_some_and(|icon| icon.starts_with("data:image/png;base64,"))
  );

  // A second open brings the window to the front.
  bench.engine.open(&app.id).await.expect("front");
  assert_eq!(bench.seen("start").len(), 1);
  assert!(
    bench
      .seen("act")
      .iter()
      .any(|act| act["action"] == "show_window")
  );

  bench.engine.close(&app.id).await.expect("close");
  let closed = bench.engine.app(&app.id).expect("app");
  assert_eq!((closed.state, closed.failure), (AppState::Stopped, None));
  // The last event can come right after the answer.
  let deadline = std::time::Instant::now() + WAIT;
  while bench.states(&app.id).last() != Some(&AppState::Stopped) {
    assert!(std::time::Instant::now() < deadline, "no last event");
    tokio::time::sleep(Duration::from_millis(5)).await;
  }
  assert_eq!(
    bench.states(&app.id),
    [
      AppState::Stopped,
      AppState::Starting,
      AppState::Running,
      AppState::Closing,
      AppState::Stopped
    ]
  );
  bench.engine.open(&app.id).await.expect("open again");
  let starts = bench.seen("start");
  assert_eq!(starts.len(), 2);
  assert_eq!(starts[0]["profile"], starts[1]["profile"]);
  assert_eq!(starts[0]["window"], true);
  assert_eq!(starts[0]["title"], "Label Probe");
}

#[tokio::test]
async fn a_window_that_may_not_come_to_the_front_is_no_failure() {
  let bench = Bench::new();
  let app = bench.added().await;
  bench.engine.open(&app.id).await.expect("open");
  bench.plan("no focus");
  bench.engine.open(&app.id).await.expect("it runs");
  let app = bench.engine.app(&app.id).expect("app");
  assert_eq!((app.state, app.failure), (AppState::Running, None));
}

#[tokio::test]
async fn the_options_reach_the_start_and_the_running_app() {
  let bench = Bench::new();
  let app = bench.added().await;
  let shared = bench.folder.path().join("shared");
  let mut options = Options {
    folder: Some(shared.to_string_lossy().into_owned()),
    theme: Theme::Dark,
    sound: false,
    notifications: false,
    ..Options::default()
  };
  let missing = bench.engine.set_options(&app.id, options.clone()).await;
  assert_eq!(
    missing.expect_err("no folder").kind,
    FailureKind::FolderMissing
  );
  std::fs::create_dir(&shared).expect("shared");
  bench
    .engine
    .set_options(&app.id, options.clone())
    .await
    .expect("options");
  bench.engine.open(&app.id).await.expect("open");
  let start = &bench.seen("start")[0];
  assert_eq!(start["shared_folder"], json!(options.folder));
  assert_eq!(
    (&start["dark"], &start["follow_theme"]),
    (&json!(true), &json!(false))
  );
  assert_eq!(
    (&start["sound"], &start["offline"]),
    (&json!(false), &json!(false))
  );
  assert_eq!(start["host_notifications"], false);

  // The theme changes at once.
  options.theme = Theme::Light;
  let live = bench.engine.set_options(&app.id, options.clone()).await;
  assert!(!live.expect("live").needs_restart);
  let has_sent = |action: &str, name: &str, value: bool| {
    let acts = bench.seen("act");
    acts
      .iter()
      .any(|act| act["action"] == action && act["arguments"][name] == value)
  };
  assert!(has_sent("set_theme", "dark", false));

  // Sound waits for the next start.
  options.sound = true;
  let waits = bench.engine.set_options(&app.id, options.clone()).await;
  assert!(waits.expect("waits").needs_restart);
  options.sound = false;
  let same = bench.engine.set_options(&app.id, options).await;
  assert!(!same.expect("same").needs_restart);
}

#[tokio::test]
async fn adb_finds_an_app_at_the_address_that_a_person_sees() {
  let bench = Bench::new();
  let app = bench.added().await;
  assert_eq!(app.adb_address, None);
  let options = Options {
    adb: true,
    ..Options::default()
  };
  let app = bench.engine.set_options(&app.id, options.clone()).await;
  let app = app.expect("options");
  let address = app.adb_address.expect("address");
  bench.engine.open(&app.id).await.expect("open");
  let port = bench.seen("start")[0]["adb_port"].clone();
  assert_eq!(address, format!("127.0.0.1:{port}"));
  bench.engine.close(&app.id).await.expect("close");

  // Another program took the port, so the app gets the next one.
  let taken = std::net::TcpListener::bind(&address).expect("bind");
  bench.engine.open(&app.id).await.expect("open again");
  let app = bench.engine.app(&app.id).expect("app");
  let next = app.adb_address.expect("next address");
  assert_ne!(next, address);
  let port = bench.seen("start")[1]["adb_port"].clone();
  assert_eq!(next, format!("127.0.0.1:{port}"));
  drop(taken);

  let off = bench.engine.set_options(&app.id, Options::default()).await;
  let off = off.expect("off");
  assert_eq!((off.adb_address, off.needs_restart), (None, true));
}

#[tokio::test]
async fn a_route_that_is_gone_never_becomes_a_direct_connection() {
  let bench = Bench::new();
  let app = bench.added().await;
  let gone = Route::Route {
    route_id: "gone".into(),
  };
  let phone = &app.phone_id;
  let refused = bench.engine.set_phone_route(phone, gone.clone(), false);
  let refused = refused.await.expect_err("no route");
  assert_eq!(refused.kind, phones::model::FailureKind::Route);
  // It was there when it was chosen.
  let set = bench.engine.phones.set_route(phone, gone, false);
  set.expect("set");
  let failure = bench.engine.open(&app.id).await.expect_err("no route");
  assert_eq!(failure.kind, FailureKind::RouteMissing);
  assert!(bench.seen("start").is_empty());
  let app = bench.engine.app(&app.id).expect("app");
  assert_eq!((app.state, app.failure), (AppState::Stopped, Some(failure)));
}

#[tokio::test]
async fn a_crash_is_kept_until_the_next_good_start() {
  let bench = Bench::new();
  let app = bench.added().await;
  bench.engine.open(&app.id).await.expect("open");
  let log = json!({ "event": "log", "level": "error", "tag": "Notes", "message": "oh no" });
  bench.fake(&app.id, "fake", log).await;
  let crash = json!({ "event": "ended", "reason": "crashed", "trace": "java.lang.Error\n at x" });
  bench.fake(&app.id, "fake", crash).await;
  let crashed = bench
    .until(&app.id, "crash", |app| app.state == AppState::Stopped)
    .await;
  let failure = crashed.failure.expect("failure");
  assert_eq!(failure.kind, FailureKind::Crashed);
  let detail = failure.detail.expect("detail");
  assert!(
    detail.starts_with("java.lang.Error") && detail.ends_with("E Notes: oh no"),
    "{detail}"
  );

  bench.plan("no start");
  let again = bench.engine.open(&app.id).await.expect_err("early crash");
  assert_eq!(again.kind, FailureKind::Crashed);
  assert_eq!(bench.engine.app(&app.id).expect("app").failure, Some(again));
  bench.plan("");
  bench.engine.open(&app.id).await.expect("good start");
  assert_eq!(bench.engine.app(&app.id).expect("app").failure, None);
}

#[tokio::test]
async fn an_app_that_leaves_by_itself_is_no_failure() {
  let bench = Bench::new();
  let app = bench.added().await;
  bench.engine.open(&app.id).await.expect("open");
  let finished = json!({ "event": "ended", "reason": "finished", "code": 0 });
  bench.fake(&app.id, "fake", finished).await;
  let app = bench
    .until(&app.id, "end", |app| app.state == AppState::Stopped)
    .await;
  assert_eq!(app.failure, None);
}

#[tokio::test]
async fn when_the_driver_dies_no_app_runs_and_the_next_open_works() {
  let bench = Bench::new();
  let first = bench.added().await;
  let second = bench
    .engine
    .duplicate(&first.id, None)
    .await
    .expect("duplicate");
  assert_ne!(second.phone_id, first.phone_id);
  tokio::try_join!(bench.engine.open(&first.id), bench.engine.open(&second.id)).expect("open");
  assert_eq!(bench.engine.open_count(), 2);
  let profiles: Vec<_> = bench
    .seen("start")
    .iter()
    .map(|s| s["profile"].clone())
    .collect();
  assert_ne!(profiles[0], profiles[1]);

  bench.fake(&first.id, "die", json!({})).await;
  for app in [&first, &second] {
    let app = bench
      .until(&app.id, "end", |app| app.state == AppState::Stopped)
      .await;
    assert_eq!(app.failure.expect("failure").kind, FailureKind::Other);
  }
  bench.engine.open(&first.id).await.expect("a new driver");
  bench.engine.kill_driver();
  bench
    .until(&first.id, "killed", |app| app.state == AppState::Stopped)
    .await;
}

#[tokio::test]
async fn a_start_that_the_driver_does_not_survive_ends() {
  let bench = Bench::new();
  let app = bench.added().await;
  bench.plan("hold start");
  let opening = {
    let (engine, id) = (bench.engine.clone(), app.id.clone());
    tokio::spawn(async move { engine.open(&id).await })
  };
  bench
    .until(&app.id, "starting", |app| app.state == AppState::Starting)
    .await;
  while bench.seen("start").is_empty() {
    tokio::time::sleep(Duration::from_millis(10)).await;
  }
  bench.engine.kill_driver();
  let failure = opening.await.expect("join").expect_err("gone");
  assert_eq!(failure.kind, FailureKind::Other);
  assert_eq!(
    bench.engine.app(&app.id).expect("app").state,
    AppState::Stopped
  );
}

#[tokio::test]
async fn an_open_right_after_a_close_waits_for_the_old_session() {
  let bench = Bench::new();
  let app = bench.added().await;
  bench.plan("data in use");
  let opening = {
    let (engine, id) = (bench.engine.clone(), app.id.clone());
    tokio::spawn(async move { engine.open(&id).await })
  };
  while bench.seen("start").len() < 3 {
    tokio::time::sleep(Duration::from_millis(20)).await;
  }
  assert_eq!(
    bench.engine.app(&app.id).expect("app").state,
    AppState::Starting
  );
  bench.plan("");
  opening.await.expect("join").expect("open");
  let open = bench.engine.app(&app.id).expect("app");
  assert_eq!((open.state, open.failure), (AppState::Running, None));
  bench.engine.close(&app.id).await.expect("close");

  // A person who closes it meanwhile is not kept waiting.
  bench.plan("data in use");
  let opening = {
    let (engine, id) = (bench.engine.clone(), app.id.clone());
    tokio::spawn(async move { engine.open(&id).await })
  };
  let tries = bench.seen("start").len();
  while bench.seen("start").len() == tries {
    tokio::time::sleep(Duration::from_millis(20)).await;
  }
  bench.engine.close(&app.id).await.expect("close");
  let told = opening.await.expect("join").expect_err("closed");
  assert_eq!(told.kind, FailureKind::Cancelled);
  bench
    .until(&app.id, "the end", |app| app.state == AppState::Stopped)
    .await;
  assert_eq!(bench.engine.app(&app.id).expect("app").failure, None);
}

#[tokio::test]
async fn an_app_without_a_picture_still_counts_as_running() {
  let bench = Bench::new();
  let app = bench.added().await;
  bench.plan("late picture");
  bench.engine.open(&app.id).await.expect("open");
  assert_eq!(
    bench.engine.app(&app.id).expect("app").state,
    AppState::Running
  );
}

#[tokio::test]
async fn a_close_during_the_start_wins() {
  let bench = Bench::new();
  let app = bench.added().await;
  bench.plan("late picture");
  let opening = {
    let (engine, id) = (bench.engine.clone(), app.id.clone());
    tokio::spawn(async move { engine.open(&id).await })
  };
  while bench.seen("start").is_empty() {
    tokio::time::sleep(Duration::from_millis(5)).await;
  }
  bench.engine.close(&app.id).await.expect("close");
  let told = opening.await.expect("join").expect_err("cancelled");
  assert_eq!(told.kind, FailureKind::Cancelled);
  let app = bench.engine.app(&app.id).expect("app");
  assert_eq!((app.state, app.failure), (AppState::Stopped, None));
  assert_eq!(bench.seen("stop").len(), 1);
}

#[tokio::test]
async fn a_missing_processor_type_is_named_and_cleared_by_setup() {
  let bench = Bench::new();
  let app = bench.added().await;
  bench.plan("missing abi");
  let failure = bench.engine.open(&app.id).await.expect_err("abi");
  assert_eq!(failure.kind, FailureKind::MissingAbi);
  assert_eq!(failure.abi.as_deref(), Some("armeabi-v7a"));

  // The fake only gets arm64 here, so the failure stays.
  bench.plan("no platform, only arm");
  bench.engine.start_setup(true, failure.abi).expect("setup");
  assert_eq!(bench.setup_ends().await, Setup::Done);
  assert_eq!(bench.downloads(), [None, abi("armeabi-v7a")]);
  assert!(bench.engine.app(&app.id).expect("app").failure.is_some());

  let entry = Failure::new(FailureKind::SetupNeeded, "setup");
  bench
    .engine
    .library
    .note(&app.id, |e| e.failure = Some(entry));
  bench.ears.heard.lock().expect("ears").clear();
  bench.engine.start_setup(true, None).expect("setup");
  assert_eq!(bench.setup_ends().await, Setup::Done);
  assert_eq!(bench.engine.app(&app.id).expect("app").failure, None);
}

#[tokio::test]
async fn setup_reports_its_steps_and_can_be_stopped() {
  let bench = Bench::new();
  bench.plan("no platform, slow setup");
  let refused = bench.engine.start_setup(false, None);
  assert!(refused.is_err());
  assert!(!bench.engine.status().await.ready);
  bench.engine.start_setup(true, None).expect("setup");
  // A second request joins the first.
  bench.engine.start_setup(true, None).expect("twice");
  let deadline = std::time::Instant::now() + WAIT;
  while !bench.setups().iter().any(|s| {
    matches!(
      s,
      Setup::Running {
        stage: Stage::Unpack,
        ..
      }
    )
  }) {
    assert!(std::time::Instant::now() < deadline, "{:?}", bench.setups());
    tokio::time::sleep(Duration::from_millis(10)).await;
  }
  let download = |s: &Setup| {
    matches!(
      s,
      Setup::Running {
        stage: Stage::Download,
        done: 500,
        total: 1000,
        ..
      }
    )
  };
  assert!(bench.setups().iter().any(download));
  bench.engine.cancel_setup();
  assert_eq!(bench.setup_ends().await, Setup::Idle);
  assert_eq!(bench.seen("setup").len(), 1);

  bench.plan("");
  let status = bench.engine.status().await;
  assert!(status.ready && status.supported);
  assert_eq!(
    (status.download_bytes, status.abis),
    (Some(0), vec!["arm64-v8a".to_string()])
  );
}

#[tokio::test]
async fn an_app_can_be_added_before_setup() {
  let empty = tempfile::tempdir().expect("folder");
  let bench = Bench::with(Programs::Managed(empty.path().join("program")));
  let app = bench.added().await;
  assert_eq!((app.name.as_str(), app.icon), ("Label Probe", None));
  let failure = bench.engine.open(&app.id).await.expect_err("no program");
  assert_eq!(failure.kind, FailureKind::SetupNeeded);
  assert_eq!(
    bench.engine.app(&app.id).expect("app").failure,
    Some(failure)
  );
  assert!(!bench.engine.status().await.ready);
}

#[tokio::test]
async fn versions_go_forward_and_keep_the_entries() {
  let bench = Bench::new();
  let app = bench.added().await;
  let same = bench
    .engine
    .add(vec![bench.apk()], false, None)
    .await
    .expect("same");
  assert_eq!(
    (same.outcome, same.app.id.as_str()),
    (Outcome::Exists, app.id.as_str())
  );

  bench.plan("newer, icon");
  let newer = bench
    .engine
    .add(vec![bench.apk()], false, None)
    .await
    .expect("newer");
  assert_eq!(newer.outcome, Outcome::Updated);
  assert_eq!(
    (newer.app.version_code, newer.app.id.as_str()),
    (99, app.id.as_str())
  );
  assert!(newer.app.icon.is_some());
  let versions = bench
    .folder
    .path()
    .join("compat")
    .join("apps")
    .join(&app.package);
  assert!(!exists(&versions.join(app.version_code.to_string())));
  let forgotten = bench.seen("forget");
  assert_eq!(forgotten.len(), 1);
  assert!(
    forgotten[0]["apk"]
      .as_str()
      .is_some_and(|apk| apk.ends_with("base.apk"))
  );

  bench.plan("");
  let older = bench
    .engine
    .add(vec![bench.apk()], false, None)
    .await
    .expect_err("older");
  assert!(older.message.contains("older"), "{older}");
}

#[tokio::test]
async fn a_file_that_is_no_app_and_a_missing_one_are_told_apart() {
  let bench = Bench::new();
  let text = bench.folder.path().join("letter.apk");
  std::fs::write(&text, "Dear all").expect("write");
  let refused = bench
    .engine
    .add(vec![text], false, None)
    .await
    .expect_err("text");
  assert_eq!(refused.kind, FailureKind::NotAnApp);
  let gone = bench
    .engine
    .add(vec!["/gone.apk".into()], false, None)
    .await;
  assert_eq!(gone.expect_err("gone").kind, FailureKind::NotFound);
  assert_eq!(bench.engine.apps().await.expect("apps"), []);
}

#[tokio::test]
async fn removing_an_entry_takes_its_data_and_the_last_one_takes_the_app() {
  let bench = Bench::new();
  let first = bench.added().await;
  let second = bench
    .engine
    .duplicate(&first.id, None)
    .await
    .expect("duplicate");
  for app in [&first, &second] {
    std::fs::create_dir_all(bench.profile(app)).expect("profile");
    std::fs::write(bench.profile(app).join("notes"), "text").expect("data");
  }
  let sizes: Vec<_> = bench
    .engine
    .apps()
    .await
    .expect("apps")
    .into_iter()
    .map(|app| app.size_bytes)
    .collect();
  assert!(
    sizes.iter().all(|size| size.is_some_and(|size| size > 4)),
    "{sizes:?}"
  );

  bench.engine.open(&first.id).await.expect("open");
  bench.engine.remove(&first.id).await.expect("remove");
  assert_eq!(bench.seen("stop").len(), 1);
  assert!(!exists(&bench.profile(&first)) && exists(&bench.profile(&second)));
  assert!(bench.engine.app(&first.id).is_err());
  bench
    .engine
    .open(&second.id)
    .await
    .expect("the other one works");
  bench.engine.remove(&second.id).await.expect("remove");
  assert!(!exists(
    &bench
      .folder
      .path()
      .join("compat")
      .join("apps")
      .join(&first.package)
  ));
  let heard = bench.ears.heard.lock().expect("ears");
  assert!(
    heard.contains(&Change::Removed(first.id)) && heard.contains(&Change::Removed(second.id))
  );
}

#[tokio::test]
async fn an_app_can_install_another_one() {
  let bench = Bench::new();
  let app = bench.added().await;
  bench.engine.open(&app.id).await.expect("open");
  // The fake reads one package from every file, so the new one is an update.
  bench.plan("newer");
  let handed = bench.profile(&app).join("handover").join("other.apk");
  std::fs::create_dir_all(handed.parent().expect("parent")).expect("folder");
  std::fs::copy(bench.apk(), &handed).expect("copy");
  let event = json!({
    "event": "install_app", "number": 7, "files": [handed], "package": "x", "label": "X",
  });
  bench.fake(&app.id, "fake", event).await;
  bench
    .until(&app.id, "installed", |app| app.version_code == 99)
    .await;
  let deadline = std::time::Instant::now() + WAIT;
  while exists(&handed) {
    assert!(std::time::Instant::now() < deadline, "the copy stays");
    tokio::time::sleep(Duration::from_millis(10)).await;
  }
  let answer = bench
    .seen("act")
    .into_iter()
    .find(|act| act["action"] == "answer_install")
    .expect("answer");
  assert_eq!(answer["arguments"], json!({ "number": 7, "error": null }));
  // The running app keeps its files until it ends.
  let versions = bench
    .folder
    .path()
    .join("compat")
    .join("apps")
    .join(&app.package);
  let old = versions.join(app.version_code.to_string());
  assert!(exists(&old));
  bench.engine.close(&app.id).await.expect("close");
  while exists(&old) {
    assert!(
      std::time::Instant::now() < deadline,
      "the old version stays"
    );
    tokio::time::sleep(Duration::from_millis(10)).await;
  }
}

#[tokio::test]
async fn quitting_ends_the_apps_and_blames_nobody() {
  let bench = Bench::new();
  let app = bench.added().await;
  bench.engine.open(&app.id).await.expect("open");
  let engine = bench.engine.clone();
  tokio::task::spawn_blocking(move || engine.shut_down())
    .await
    .expect("quit");
  assert!(exists(&bench.folder.path().join("compat").join("finished")));
  let app = bench
    .until(&app.id, "end", |app| app.state == AppState::Stopped)
    .await;
  assert_eq!(app.failure, None);
  let late = bench.engine.open(&app.id).await.expect_err("too late");
  assert_eq!(late.kind, FailureKind::Cancelled);
}

#[tokio::test]
async fn an_app_runs_only_after_somebody_opened_it() {
  let bench = Bench::new();
  let app = bench.added().await;
  bench.engine.start_setup(true, None).expect("setup");
  assert_eq!(bench.setup_ends().await, Setup::Done);
  let prepared = bench.data().join("prepared");
  bench.wait_a_moment().await;
  assert!(!exists(&prepared), "the app ran before anyone opened it");

  bench.engine.open(&app.id).await.expect("open");
  bench.engine.close(&app.id).await.expect("close");
  let deadline = std::time::Instant::now() + WAIT;
  while !exists(&prepared) {
    assert!(
      std::time::Instant::now() < deadline,
      "not prepared after the first close"
    );
    tokio::time::sleep(Duration::from_millis(10)).await;
  }
  // Once is enough for a version.
  std::fs::remove_file(&prepared).expect("remove");
  bench.engine.open(&app.id).await.expect("open");
  bench.engine.close(&app.id).await.expect("close");
  bench.wait_a_moment().await;
  assert!(!exists(&prepared), "prepared twice");
}

#[tokio::test]
async fn a_damaged_list_costs_nobody_their_data() {
  let bench = Bench::new();
  let app = bench.added().await;
  let messages = bench.save_something(&app);
  let list = bench.data().join("library.json");
  bench.engine.shut_down();
  std::fs::write(&list, "{ broken").expect("damage");
  std::fs::write(bench.data().join("library.json.bak"), "{ broken").expect("damage");
  let bench = bench.again();
  let told = bench
    .engine
    .apps()
    .await
    .expect_err("a word about the list");
  assert!(told.message.contains("list of apps"), "{told}");
  // The person goes on, and the next start finds a list that is whole.
  bench
    .engine
    .add(vec![bench.apk()], false, None)
    .await
    .expect("add");
  let bench = bench.again();
  bench.wait_a_moment().await;
  assert!(exists(&messages), "the data went with the list");
  let _ = bench.engine.apps().await;
  let apps = bench.engine.apps().await.expect("apps");
  assert!(apps.iter().any(|known| known.id == app.id), "{apps:?}");
}

#[tokio::test]
async fn a_list_that_is_gone_comes_back_from_its_backup() {
  let bench = Bench::new();
  let app = bench.added().await;
  bench
    .engine
    .rename(&app.id, "Work")
    .await
    .expect("a second write");
  let list = bench.data().join("library.json");
  bench.engine.shut_down();
  std::fs::write(&list, "{ broken").expect("damage");
  // The first start reads the backup and changes nothing.
  let bench = bench.again();
  assert!(bench.engine.app(&app.id).is_ok());
  let bench = bench.again();
  assert!(
    bench.engine.app(&app.id).is_ok(),
    "the second start has no list"
  );
}

#[tokio::test]
async fn an_app_added_during_the_cleanup_stays() {
  let bench = Bench::new();
  let stranger = bench
    .data()
    .join("profiles")
    .join("org.other")
    .join("0123456789ab");
  bench.added().await;
  std::fs::create_dir_all(&stranger).expect("a new entry that the list does not know yet");
  let bench = bench.again();
  bench.wait_a_moment().await;
  assert!(exists(&stranger));
}

#[tokio::test]
async fn an_app_removed_during_setup_does_not_come_back() {
  let bench = Bench::new();
  bench.plan("no platform, no inspect");
  let app = bench.added().await;
  bench.plan("no platform, real name, hold inspect");
  bench.engine.start_setup(true, None).expect("setup");
  bench
    .wait_for("setup reads the app", |b| b.seen("inspect").len() == 2)
    .await;
  bench.engine.remove(&app.id).await.expect("remove");
  bench.plan("no platform, real name");
  assert_eq!(bench.setup_ends().await, Setup::Done);
  assert_eq!(bench.engine.apps().await.expect("apps"), []);
}

#[tokio::test]
async fn one_app_never_runs_twice_on_the_same_data() {
  let bench = Bench::new();
  let app = bench.added().await;
  let messages = bench.save_something(&app);
  bench.plan("hold start");
  let opening = {
    let (engine, id) = (bench.engine.clone(), app.id.clone());
    tokio::spawn(async move { engine.open(&id).await })
  };
  bench.asked("start").await;
  let _ = bench.engine.close(&app.id).await;
  assert!(opening.await.expect("join").is_err());
  assert_eq!(
    bench.engine.app(&app.id).expect("app").state,
    AppState::Closing
  );
  assert!(
    bench.engine.remove(&app.id).await.is_err(),
    "its data is in use"
  );
  assert!(exists(&messages));
  assert!(
    bench.engine.open(&app.id).await.is_err(),
    "the first start is not over"
  );
  assert_eq!(bench.seen("start").len(), 1);

  bench.plan("");
  bench
    .until(&app.id, "the end of the first start", |app| {
      app.state == AppState::Stopped
    })
    .await;
  assert_eq!(bench.seen("stop").len(), 1);
  bench.engine.open(&app.id).await.expect("open");
}

#[tokio::test]
async fn a_cancel_before_the_download_stops_it() {
  for _ in 0..4 {
    let bench = Bench::new();
    bench.plan("no platform, slow setup, hold platform");
    bench.engine.start_setup(true, None).expect("setup");
    bench.asked("platform").await;
    bench.engine.cancel_setup();
    bench.plan("no platform, slow setup");
    assert_eq!(bench.setup_ends().await, Setup::Idle);
    assert_eq!(bench.seen("setup").len(), 0);
  }
}

#[tokio::test]
async fn an_older_program_runs_until_the_new_one_is_there() {
  let folder = tempfile::tempdir().expect("folder");
  let name = format!("bareapk{}", std::env::consts::EXE_SUFFIX);
  for version in ["0.0.8", "0.0.9"] {
    std::fs::create_dir_all(folder.path().join(version)).expect("version");
    std::fs::write(folder.path().join(version).join(&name), "x").expect("program");
  }
  let programs = Programs::Managed(folder.path().to_path_buf());
  let found = programs.find().expect("a program");
  assert_eq!(found.path, folder.path().join("0.0.9").join(&name));
  assert!(!programs.is_current());
  programs.discard_old();
  assert!(programs.find().is_some(), "the only program is gone");

  let pinned = folder.path().join(&super::program::pins().version);
  std::fs::create_dir_all(&pinned).expect("version");
  std::fs::write(pinned.join(&name), "x").expect("program");
  assert_eq!(programs.find().expect("a program").path, pinned.join(&name));
  programs.discard_old();
  assert!(!exists(&folder.path().join("0.0.9")) && exists(&pinned));
}

#[tokio::test]
async fn an_update_from_another_maker_is_refused() {
  let bench = Bench::new();
  let app = bench.added().await;
  bench.plan("newer, other maker");
  let refused = bench
    .engine
    .add(vec![bench.apk()], false, None)
    .await
    .expect_err("refused");
  assert!(refused.message.contains("another maker"), "{refused}");
  assert_eq!(
    bench.engine.app(&app.id).expect("app").version_code,
    app.version_code
  );
  // A maker can change the key and says so.
  bench.plan("newer, other maker, new key of the maker");
  let updated = bench
    .engine
    .add(vec![bench.apk()], false, None)
    .await
    .expect("update");
  assert_eq!(updated.outcome, Outcome::Updated);
}

#[tokio::test]
async fn no_app_gets_a_disk_the_home_folder_or_the_files_of_emufleet() {
  let bench = Bench::new();
  let app = bench.added().await;
  let mut refused = vec![
    crate::paths::config_dir(),
    crate::paths::config_dir().join("compat"),
  ];
  std::fs::create_dir_all(&refused[1]).expect("own");
  refused.extend(dirs::home_dir().filter(|home| home.is_dir()));
  if cfg!(unix) {
    refused.push("/".into());
  }
  for folder in refused {
    let options = Options {
      folder: Some(folder.to_string_lossy().into_owned()),
      ..Options::default()
    };
    let answer = bench.engine.set_options(&app.id, options).await;
    assert!(answer.is_err(), "{} was taken", folder.display());
  }
}

#[test]
fn an_archive_full_of_junk_ends_soon() {
  let folder = tempfile::tempdir().expect("folder");
  let junk = testing::zip(
    &folder.path().join("one.zip"),
    &[("0.apk", &vec![0; 16 << 20])],
  );
  let mut one = zip::ZipArchive::new(std::fs::File::open(junk).expect("open")).expect("zip");
  let path = folder.path().join("junk.apks");
  let mut out = zip::ZipWriter::new(std::fs::File::create(&path).expect("create"));
  for number in 0..5000 {
    let entry = one.by_index_raw(0).expect("entry");
    out
      .raw_copy_file_rename(entry, format!("{number}.apk"))
      .expect("copy");
  }
  out.finish().expect("finish");
  let began = std::time::Instant::now();
  assert!(super::apk::read(&[path]).is_err());
  assert!(
    began.elapsed() < Duration::from_secs(8),
    "{:?}",
    began.elapsed()
  );
}

#[tokio::test]
async fn an_update_of_an_open_app_waits_for_its_next_start() {
  let bench = Bench::new();
  let app = bench.added().await;
  bench.engine.open(&app.id).await.expect("open");
  bench.plan("newer");
  let updated = bench
    .engine
    .add(vec![bench.apk()], false, None)
    .await
    .expect("update");
  assert!(updated.app.needs_restart, "the window has the old version");
  bench.engine.close(&app.id).await.expect("close");
  bench.engine.open(&app.id).await.expect("open");
  assert!(!bench.engine.app(&app.id).expect("app").needs_restart);
}

#[tokio::test]
async fn a_computer_without_a_program_is_not_supported() {
  let empty = tempfile::tempdir().expect("folder");
  let bench = Bench::with(Programs::Managed(empty.path().join("program")));
  let status = bench.engine.status().await;
  assert_eq!(status.supported, Programs::pin().is_some());
}

#[tokio::test]
async fn what_is_missing_has_a_kind_of_its_own() {
  let bench = Bench::new();
  let app = bench.added().await;
  let kind = |failure: &Failure| json!(failure)["kind"].clone();
  let away = bench.folder.path().join("usb");
  std::fs::create_dir(&away).expect("folder");
  let with_folder = Options {
    folder: Some(away.to_string_lossy().into_owned()),
    ..Options::default()
  };
  bench
    .engine
    .set_options(&app.id, with_folder)
    .await
    .expect("set");
  std::fs::remove_dir(&away).expect("the disk is out");
  let failure = bench.engine.open(&app.id).await.expect_err("no folder");
  assert_eq!(kind(&failure), "folder_missing");
}

#[tokio::test]
async fn a_drop_on_a_window_that_fails_reaches_the_main_window() {
  let bench = Bench::new();
  let app = bench.added().await;
  bench.engine.open(&app.id).await.expect("open");
  let letter = bench.folder.path().join("letter.apk");
  std::fs::write(&letter, "Dear all").expect("write");
  let event = json!({ "event": "open_app", "path": letter });
  bench.fake(&app.id, "fake", event).await;
  let deadline = std::time::Instant::now() + WAIT;
  let problem = loop {
    let heard = bench.ears.heard.lock().expect("ears").clone();
    let problem = heard.into_iter().find_map(|change| match change {
      Change::Problem(problem) => Some(problem),
      _ => None,
    });
    if let Some(problem) = problem {
      break problem;
    }
    assert!(std::time::Instant::now() < deadline, "no word about it");
    tokio::time::sleep(Duration::from_millis(10)).await;
  };
  assert_eq!(
    (problem.app_id.as_deref(), problem.name.as_str()),
    (None, "letter.apk")
  );
  assert_eq!(problem.failure.kind, FailureKind::NotAnApp);
}

#[tokio::test]
async fn a_removal_that_was_cut_off_is_finished_at_the_next_start() {
  let bench = Bench::new();
  let app = bench.added().await;
  let messages = bench.save_something(&app);
  bench.engine.library.begin_removal(&app.id).expect("begin");
  let bench = bench.again();
  let deadline = std::time::Instant::now() + WAIT;
  while exists(&messages) || bench.engine.app(&app.id).is_ok() {
    assert!(
      std::time::Instant::now() < deadline,
      "the removal is not finished"
    );
    tokio::time::sleep(Duration::from_millis(10)).await;
  }
}

#[tokio::test]
async fn an_open_app_changes_its_network_at_once_and_leaves_no_way_open() {
  use crate::egress::{model::ProxyInput, service, testing};
  let save = async |name: &str| {
    let input = ProxyInput {
      name: Some(name.to_string()),
      link: Some(format!("socks5://{}", testing::closed_port())),
      ..ProxyInput::default()
    };
    service::save_proxy(input).await.expect("save").id
  };
  let (first, second) = (save("one").await, save("two").await);
  let bench = Bench::new();
  let app = bench.added().await;
  let sent = || {
    assert!(!bench.engine.app(&app.id).expect("app").needs_restart);
    let mut acts = bench.seen("act");
    acts.retain(|act| act["action"] == "set_network");
    let sent = acts.pop().expect("act")["arguments"].clone();
    let proxy = sent["proxy"].as_str().map(str::to_string);
    (sent["online"] == true, proxy)
  };
  let set = async |id: &str| {
    let route = Route::Route {
      route_id: id.to_string(),
    };
    let set = bench.engine.set_phone_route(&app.phone_id, route, false);
    set.await.expect("route");
    sent()
  };
  let connect = async |kind: Value| {
    let change = json!({ "network": { "kind": kind } });
    let change = change.as_object().expect("object").clone();
    let changed = bench.engine.change_phone(&app.phone_id, change);
    changed.await.expect("network");
    sent()
  };
  let answers = |proxy: &str| {
    let address = proxy.rsplit_once('@').expect("a login").1;
    std::net::TcpStream::connect(address).is_ok()
  };
  // The gateway closes a moment after the order.
  let closes = async |proxy: &str| {
    let deadline = std::time::Instant::now() + WAIT;
    while answers(proxy) {
      assert!(std::time::Instant::now() < deadline, "the gateway stays");
      tokio::time::sleep(Duration::from_millis(10)).await;
    }
  };
  bench.engine.open(&app.id).await.expect("open");
  let (online, one) = set(&first).await;
  let one = one.expect("a gateway");
  assert!(online && answers(&one));
  // From route to route the gateway stays.
  assert_eq!(set(&second).await, (true, Some(one.clone())));
  // Without a network the app has no way out, and the route comes back.
  assert!(!connect(json!("none")).await.0);
  assert_eq!(connect(Value::Null).await, (true, Some(one.clone())));
  let direct = bench
    .engine
    .set_phone_route(&app.phone_id, Route::Computer, false);
  direct.await.expect("direct");
  assert_eq!(sent(), (true, None));
  closes(&one).await;
  let (_, again) = set(&first).await;
  let again = again.expect("a gateway");
  assert!(answers(&again));
  bench.engine.close(&app.id).await.expect("close");
  closes(&again).await;
}

// ---------------------------------------------------------------------------
// Another build with the same version number
// ---------------------------------------------------------------------------

impl Bench {
  /// The app again, with the same version number and other contents.
  fn rebuilt(&self, contents: &str) -> PathBuf {
    let path = self.folder.path().join(format!("build-{contents}.apk"));
    let entries: [(&str, &[u8]); 3] = [
      ("AndroidManifest.xml", testing::MANIFEST),
      ("resources.arsc", testing::TABLE),
      ("assets/build", contents.as_bytes()),
    ];
    testing::zip(&path, &entries)
  }

  /// The folders with files of an app.
  fn builds(&self, app: &App) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(self.data().join("apps").join(&app.package))
      .into_iter()
      .flatten()
      .flatten()
      .map(|entry| entry.file_name().to_string_lossy().into_owned())
      .collect();
    names.sort();
    names
  }

  /// The APK that the last start got.
  fn started_apk(&self) -> PathBuf {
    let start = self.seen("start").pop().expect("start");
    PathBuf::from(start["apk"].as_str().expect("apk"))
  }
}

fn same_bytes(a: &Path, b: &Path) -> bool {
  std::fs::read(a).expect("read") == std::fs::read(b).expect("read")
}

#[tokio::test]
async fn another_build_of_the_same_version_replaces_the_files_and_keeps_the_data() {
  let bench = Bench::new();
  let first = bench.added().await;
  let second = bench
    .engine
    .duplicate(&first.id, None)
    .await
    .expect("duplicate");
  let messages = [&first, &second].map(|app| bench.save_something(app));
  bench.engine.open(&first.id).await.expect("open");
  let old = bench.started_apk();

  let build = bench.rebuilt("two");
  let updated = bench
    .engine
    .add(vec![build.clone()], false, None)
    .await
    .expect("update");
  assert_eq!(updated.outcome, Outcome::Updated);
  assert_eq!(updated.app.id, first.id);
  assert_eq!(updated.app.version_code, first.version_code);
  // The window has the build that it was opened with, and its files.
  assert_eq!(updated.app.state, AppState::Running);
  assert!(updated.app.needs_restart);
  assert!(same_bytes(&old, &bench.apk()));

  // The other entry gets the new files at once.
  bench.engine.open(&second.id).await.expect("open the other");
  assert!(same_bytes(&bench.started_apk(), &build));
  let other = bench.engine.app(&second.id).expect("app");
  assert!(!other.needs_restart);

  let same = bench
    .engine
    .add(vec![build.clone()], false, None)
    .await
    .expect("same");
  assert_eq!(same.outcome, Outcome::Exists);

  for app in [&first, &second] {
    bench.engine.close(&app.id).await.expect("close");
  }
  let deadline = std::time::Instant::now() + WAIT;
  while bench.builds(&first).len() > 1 {
    assert!(
      std::time::Instant::now() < deadline,
      "old files stay: {:?}",
      bench.builds(&first)
    );
    tokio::time::sleep(Duration::from_millis(10)).await;
  }
  bench.engine.open(&first.id).await.expect("open again");
  assert!(same_bytes(&bench.started_apk(), &build));
  assert!(!bench.engine.app(&first.id).expect("app").needs_restart);
  assert!(messages.iter().all(|file| exists(file)));
  // BareAPK also forgets what it made of the old files.
  let forgotten = bench.seen("forget");
  assert_eq!(forgotten.len(), 1);
  assert_eq!(forgotten[0]["apk"].as_str(), old.to_str());
}

#[tokio::test]
async fn many_builds_while_the_app_is_open_leave_only_the_last() {
  let bench = Bench::new();
  let app = bench.added().await;
  bench.engine.open(&app.id).await.expect("open");
  let mut last = bench.apk();
  for contents in ["two", "three", "four"] {
    last = bench.rebuilt(contents);
    let updated = bench
      .engine
      .add(vec![last.clone()], false, None)
      .await
      .expect("update");
    assert_eq!(updated.outcome, Outcome::Updated, "{contents}");
  }
  // Back to the first build is an update too.
  let back = bench
    .engine
    .add(vec![bench.apk()], false, None)
    .await
    .expect("back");
  assert_eq!(back.outcome, Outcome::Updated);
  bench
    .engine
    .add(vec![last.clone()], false, None)
    .await
    .expect("the last");
  bench.engine.close(&app.id).await.expect("close");
  let bench = bench.again();
  bench
    .engine
    .open(&app.id)
    .await
    .expect("open after a restart");
  assert!(same_bytes(&bench.started_apk(), &last));
  bench.engine.close(&app.id).await.expect("close");
  let deadline = std::time::Instant::now() + WAIT;
  while bench.builds(&app).len() > 1 {
    assert!(
      std::time::Instant::now() < deadline,
      "old files stay: {:?}",
      bench.builds(&app)
    );
    tokio::time::sleep(Duration::from_millis(10)).await;
  }
}

#[tokio::test]
async fn another_build_from_another_maker_is_refused() {
  let bench = Bench::new();
  let app = bench.added().await;
  bench.plan("other maker");
  let refused = bench
    .engine
    .add(vec![bench.rebuilt("two")], false, None)
    .await
    .expect_err("it would get the data of the app");
  assert!(refused.message.contains("another maker"), "{refused}");
  bench.plan("");
  bench.engine.open(&app.id).await.expect("open");
  assert!(same_bytes(&bench.started_apk(), &bench.apk()));
}

#[tokio::test]
async fn a_build_that_cannot_be_saved_leaves_the_old_one() {
  let bench = Bench::new();
  let app = bench.added().await;
  bench.engine.library.flush();
  let list = bench.data().join("library.json");
  let text = std::fs::read(&list).expect("list");
  // A folder in place of the list: the write cannot work.
  std::fs::remove_file(&list).expect("remove");
  std::fs::create_dir_all(list.join("in")).expect("block");
  let failed = bench
    .engine
    .add(vec![bench.rebuilt("two")], false, None)
    .await;
  assert!(failed.is_err());
  assert_eq!(bench.builds(&app).len(), 1);
  std::fs::remove_dir_all(&list).expect("unblock");
  std::fs::write(&list, text).expect("list");
  bench.engine.open(&app.id).await.expect("open");
  assert!(same_bytes(&bench.started_apk(), &bench.apk()));
}

#[tokio::test]
async fn a_list_that_is_lost_comes_back_with_the_newest_build() {
  let bench = Bench::new();
  let app = bench.added().await;
  bench.save_something(&app);
  // The app is open, so the first build is still on the disk.
  bench.engine.open(&app.id).await.expect("open");
  let build = bench.rebuilt("two");
  bench
    .engine
    .add(vec![build.clone()], false, None)
    .await
    .expect("update");
  assert_eq!(bench.builds(&app).len(), 2);
  bench.engine.shut_down();
  for name in ["library.json", "library.json.bak"] {
    std::fs::write(bench.data().join(name), "{ broken").expect("damage");
  }
  let bench = bench.again();
  let _ = bench.engine.apps().await;
  bench.engine.open(&app.id).await.expect("open");
  assert!(same_bytes(&bench.started_apk(), &build));
}

#[tokio::test]
async fn a_build_that_comes_while_the_app_ends_keeps_its_files() {
  let bench = Bench::new();
  let app = bench.added().await;
  bench.engine.open(&app.id).await.expect("open");
  // An add that has put its files there and is about to say so in the list.
  let adding = bench.engine.adding.lock().await;
  let files = [bench.rebuilt("two")];
  let stored = bench.engine.folders.store(&app.package, 0, &files);
  let (build, _) = stored.expect("store");
  bench.engine.close(&app.id).await.expect("close");
  bench.wait_a_moment().await;
  assert!(bench.builds(&app).contains(&build.to_string()));
  drop(adding);
}

// ---------------------------------------------------------------------------
// A person drops an app
// ---------------------------------------------------------------------------

impl Bench {
  /// An app with machine code for these processor types. `letter` tells its
  /// package from others.
  fn native(&self, letter: char, abis: &[&str]) -> PathBuf {
    let path = self.folder.path().join(format!("native-{letter}.apk"));
    let named = |bytes: &[u8]| {
      let was = String::from("labelprobe");
      let will = format!("labelprob{letter}");
      let wide = |text: &str| -> Vec<u8> { text.bytes().flat_map(|byte| [byte, 0]).collect() };
      replaced(
        &replaced(bytes, was.as_bytes(), will.as_bytes()),
        &wide(&was),
        &wide(&will),
      )
    };
    let manifest = named(testing::MANIFEST);
    let libraries: Vec<String> = abis
      .iter()
      .map(|abi| format!("lib/{abi}/libmain.so"))
      .collect();
    let mut entries: Vec<(&str, &[u8])> = vec![
      ("AndroidManifest.xml", &manifest),
      ("resources.arsc", testing::TABLE),
    ];
    entries.extend(libraries.iter().map(|name| (name.as_str(), &b"code"[..])));
    testing::zip(&path, &entries)
  }

  /// A person drops an app on the main window.
  async fn dropped(&self, file: PathBuf) -> App {
    let added = self.engine.add(vec![file], true, None).await.expect("drop");
    added.app
  }

  /// Lines that the fake has written down.
  fn lines(&self, name: &str) -> Vec<String> {
    let text = std::fs::read_to_string(self.data().join(name)).unwrap_or_default();
    text.lines().map(str::to_string).collect()
  }

  /// Packages whose first start is prepared, each time that it was done.
  fn prepared(&self) -> Vec<String> {
    let apps = self.data().join("apps");
    let packages = self.lines("prepared").into_iter().map(|file| {
      let below = Path::new(&file)
        .strip_prefix(&apps)
        .expect("a file of ours");
      below
        .iter()
        .next()
        .expect("package")
        .to_string_lossy()
        .into()
    });
    let mut packages: Vec<String> = packages.collect();
    packages.sort();
    packages
  }

  async fn wait_for(&self, what: &str, is_it: impl Fn(&Self) -> bool) {
    let deadline = std::time::Instant::now() + WAIT;
    while !is_it(self) {
      assert!(
        std::time::Instant::now() < deadline,
        "{what}: {:?}",
        self.setups().last()
      );
      tokio::time::sleep(Duration::from_millis(5)).await;
    }
  }

  fn is_setting_up(&self, app: &App) -> bool {
    self.engine.app(&app.id).expect("app").setting_up
  }

  /// What the windows heard about `setting_up` of an entry, without repeats.
  fn told_setting_up(&self, id: &str) -> Vec<bool> {
    let heard = self.ears.heard.lock().expect("ears");
    let mut told: Vec<bool> = heard
      .iter()
      .filter_map(|change| match change {
        Change::App(app) if app.id == id => Some(app.setting_up),
        _ => None,
      })
      .collect();
    told.dedup();
    told
  }

  /// The processor type of each download.
  fn downloads(&self) -> Vec<Option<String>> {
    let all = self.seen("setup").into_iter();
    all
      .map(|request| request["abi"].as_str().map(str::to_string))
      .collect()
  }
}

fn replaced(bytes: &[u8], was: &[u8], will: &[u8]) -> Vec<u8> {
  let mut out = bytes.to_vec();
  for at in 0..=out.len().saturating_sub(was.len()) {
    if out[at..].starts_with(was) {
      out[at..at + will.len()].copy_from_slice(will);
    }
  }
  out
}

fn abi(name: &str) -> Option<String> {
  Some(name.to_string())
}

#[tokio::test]
async fn a_dropped_app_is_set_up_without_another_press() {
  let bench = Bench::new();
  bench.plan("no platform, hold setup");
  let app = bench.dropped(bench.apk()).await;
  assert!(app.setting_up);
  bench
    .wait_for("no download", |b| b.downloads().len() == 1)
    .await;
  assert!(bench.is_setting_up(&app));
  bench.plan("no platform");
  assert_eq!(bench.setup_ends().await, Setup::Done);
  bench
    .wait_for("not told", |b| b.told_setting_up(&app.id) == [true, false])
    .await;
  bench
    .wait_for("not prepared", |b| b.prepared().len() == 1)
    .await;
  assert!(bench.seen("start").is_empty(), "nobody has opened it");
  assert!(!bench.is_setting_up(&app));
  bench.engine.open(&app.id).await.expect("open");
}

#[tokio::test]
async fn a_dropped_app_gets_its_libraries_before_its_first_open() {
  let bench = Bench::new();
  // Everything is there for an app like this one.
  let both = bench.native('a', &["arm64-v8a", "armeabi-v7a"]);
  let app = bench.dropped(both).await;
  assert!(!app.setting_up);
  bench
    .wait_for("not prepared", |b| b.prepared().len() == 1)
    .await;
  assert!(bench.downloads().is_empty());

  let app = bench.dropped(bench.native('b', &["armeabi-v7a"])).await;
  assert!(app.setting_up);
  assert_eq!(bench.setup_ends().await, Setup::Done);
  assert_eq!(bench.downloads(), [abi("armeabi-v7a")]);
  assert!(!bench.is_setting_up(&app));
  bench
    .wait_for("not prepared", |b| b.prepared().len() == 2)
    .await;
  // No phone runs this one, so there is nothing to get.
  let file = bench.native('c', &["x86_64"]);
  let refused = bench.engine.add(vec![file], true, None).await;
  assert_eq!(refused.expect_err("x86").kind, FailureKind::WrongProcessor);
  bench.wait_a_moment().await;
  assert_eq!(bench.downloads().len(), 1);
}

#[tokio::test]
async fn several_dropped_apps_get_what_they_need_and_nothing_twice() {
  let bench = Bench::new();
  bench.plan("no platform, hold setup");
  let mut apps = vec![bench.dropped(bench.apk()).await];
  bench
    .wait_for("no download", |b| b.downloads().len() == 1)
    .await;
  // These come while the first download runs.
  for (letter, abis) in [
    ('a', &["armeabi-v7a"][..]),
    ('b', &["armeabi-v7a", "x86"]),
    ('c', &["armeabi"]),
    ('d', &["arm64-v8a"]),
  ] {
    apps.push(bench.dropped(bench.native(letter, abis)).await);
  }
  assert!(apps.iter().all(|app| bench.is_setting_up(app)));
  bench.plan("no platform");
  assert_eq!(bench.setup_ends().await, Setup::Done);
  let mut downloads = bench.downloads();
  downloads.sort();
  assert_eq!(downloads, [None, abi("armeabi-v7a")]);
  assert!(!apps.iter().any(|app| bench.is_setting_up(app)));
  bench
    .wait_for("not prepared", |b| b.prepared().len() == 5)
    .await;
  bench.wait_a_moment().await;
  let mut packages: Vec<String> = apps.into_iter().map(|app| app.package).collect();
  packages.sort();
  assert_eq!(bench.prepared(), packages, "each one once");
}

#[tokio::test]
async fn an_app_opens_at_once_while_it_is_prepared() {
  let bench = Bench::new();
  bench.plan("slow prepare");
  let app = bench.dropped(bench.apk()).await;
  bench
    .wait_for("not begun", |b| b.lines("preparing").len() == 1)
    .await;
  assert!(!bench.is_setting_up(&app), "it can open");
  bench.engine.open(&app.id).await.expect("open");
  assert!(bench.prepared().is_empty());
  bench.plan("");
  bench
    .wait_for("not prepared", |b| b.prepared().len() == 1)
    .await;
}

#[tokio::test]
async fn a_setup_prepares_the_apps_from_before_but_not_those_of_an_agent() {
  let bench = Bench::new();
  let old = bench.added().await;
  bench.engine.library.flush();
  bench.engine.shut_down();
  // The list of an EmuFleet that did not ask who had added an app.
  let list = bench.data().join("library.json");
  let mut contents: Value =
    serde_json::from_slice(&std::fs::read(&list).expect("list")).expect("json");
  let package = contents["packages"][0].as_object_mut().expect("package");
  package.retain(|key, _| key != "waitsForOpen" && key != "abis");
  std::fs::write(&list, contents.to_string()).expect("list");
  let bench = bench.again();
  let agent = bench.native('a', &[]);
  bench
    .engine
    .add(vec![agent], false, None)
    .await
    .expect("add");
  bench.engine.start_setup(true, None).expect("setup");
  assert_eq!(bench.setup_ends().await, Setup::Done);
  bench
    .wait_for("not prepared", |b| b.prepared().len() == 1)
    .await;
  bench.wait_a_moment().await;
  assert_eq!(bench.prepared(), [old.package]);
}

#[tokio::test]
async fn a_setup_that_was_cut_off_goes_on_at_the_next_start() {
  let bench = Bench::new();
  bench.plan("no platform, hold setup");
  let app = bench.dropped(bench.native('a', &["armeabi-v7a"])).await;
  bench
    .wait_for("no download", |b| b.downloads().len() == 1)
    .await;
  let bench = bench.again();
  // No window has asked for anything yet.
  bench
    .wait_for("not again", |b| b.downloads().len() == 2)
    .await;
  assert!(bench.is_setting_up(&app));
  bench.plan("no platform");
  assert_eq!(bench.setup_ends().await, Setup::Done);
  assert!(!bench.is_setting_up(&app));
  bench
    .wait_for("not prepared", |b| b.prepared().len() == 1)
    .await;
  // It is done, so the next start has nothing to do.
  let before = bench.downloads().len();
  let bench = bench.again();
  bench.wait_a_moment().await;
  assert_eq!(bench.downloads().len(), before);
  assert!(bench.setups().is_empty(), "{:?}", bench.setups());
}

#[tokio::test]
async fn a_setup_that_a_person_stopped_stays_stopped_until_the_next_drop() {
  let bench = Bench::new();
  bench.plan("no platform, slow setup");
  let app = bench.dropped(bench.apk()).await;
  bench
    .wait_for("no download", |b| b.downloads().len() == 1)
    .await;
  bench.engine.cancel_setup();
  assert_eq!(bench.setup_ends().await, Setup::Idle);
  assert!(!bench.is_setting_up(&app));
  bench
    .wait_for("not told", |b| b.told_setting_up(&app.id) == [true, false])
    .await;
  bench.plan("no platform");
  let bench = bench.again();
  bench.wait_a_moment().await;
  assert_eq!(bench.downloads().len(), 1);
  assert!(!bench.is_setting_up(&app));

  let other = bench.dropped(bench.native('a', &[])).await;
  assert!(other.setting_up && bench.is_setting_up(&app));
  assert_eq!(bench.setup_ends().await, Setup::Done);
  bench
    .wait_for("not prepared", |b| b.prepared().len() == 2)
    .await;
}

#[tokio::test]
async fn a_drop_right_after_a_stop_counts() {
  for _ in 0..4 {
    let bench = Bench::new();
    bench.plan("no platform, slow setup");
    bench.dropped(bench.apk()).await;
    bench
      .wait_for("no download", |b| b.downloads().len() == 1)
      .await;
    bench.plan("no platform");
    bench.engine.cancel_setup();
    let app = bench.dropped(bench.native('a', &[])).await;
    bench
      .wait_for("the stop has won", |b| {
        b.setups().last() == Some(&Setup::Done)
      })
      .await;
    assert!(!bench.is_setting_up(&app));
  }
}

#[tokio::test]
async fn a_setup_without_a_network_goes_on_when_it_is_back() {
  let bench = Bench::new();
  bench.plan("no platform, no network");
  let app = bench.dropped(bench.apk()).await;
  let waits = |setup: &Setup| matches!(setup, Setup::Running { offline: true, .. });
  bench
    .wait_for("no word about the network", |b| {
      b.setups().last().is_some_and(waits)
    })
    .await;
  assert!(bench.is_setting_up(&app));
  bench.plan("no platform");
  bench
    .wait_for("it does not go on", |b| {
      b.setups().last() == Some(&Setup::Done)
    })
    .await;
  assert!(!bench.is_setting_up(&app));

  // A stop also ends the wait.
  let bench = Bench::new();
  bench.plan("no platform, no network");
  bench.dropped(bench.apk()).await;
  bench
    .wait_for("no word about the network", |b| {
      b.setups().last().is_some_and(waits)
    })
    .await;
  bench.engine.cancel_setup();
  assert_eq!(bench.setup_ends().await, Setup::Idle);
}

#[tokio::test]
async fn a_setup_that_was_refused_fails_and_the_next_start_tries_again() {
  let bench = Bench::new();
  bench.plan("no platform, refused");
  let app = bench.dropped(bench.apk()).await;
  let end = bench.setup_ends().await;
  assert!(matches!(&end, Setup::Failed { .. }), "{end:?}");
  assert!(!bench.is_setting_up(&app));
  bench.wait_a_moment().await;
  assert_eq!(bench.downloads().len(), 1);
  bench.plan("no platform");
  let bench = bench.again();
  assert_eq!(bench.setup_ends().await, Setup::Done);
  assert!(!bench.is_setting_up(&app));
}

#[tokio::test]
async fn an_app_dropped_on_a_window_opens_when_its_libraries_are_there() {
  let bench = Bench::new();
  let first = bench.added().await;
  bench.engine.open(&first.id).await.expect("open");
  bench.plan("hold setup");
  let file = bench.native('a', &["armeabi-v7a"]);
  let event = json!({ "event": "open_app", "path": file });
  bench.fake(&first.id, "fake", event).await;
  bench
    .wait_for("no download", |b| b.downloads().len() == 1)
    .await;
  assert_eq!(bench.seen("start").len(), 1);
  bench.plan("");
  bench
    .wait_for("it does not open", |b| b.seen("start").len() == 2)
    .await;
}

#[tokio::test]
async fn a_removed_app_is_not_prepared_any_more() {
  let bench = Bench::new();
  bench.plan("slow prepare");
  let app = bench.dropped(bench.apk()).await;
  bench
    .wait_for("not begun", |b| b.lines("preparing").len() == 1)
    .await;
  bench.engine.remove(&app.id).await.expect("remove");
  assert!(!exists(&bench.data().join("apps").join(&app.package)));
  bench.plan("");
  bench.wait_a_moment().await;
  assert!(bench.prepared().is_empty(), "it went on without the app");
}

#[tokio::test]
async fn an_app_that_was_not_prepared_in_time_is_prepared_at_the_next_start() {
  let bench = Bench::new();
  bench.plan("slow prepare");
  let app = bench.dropped(bench.apk()).await;
  bench
    .wait_for("not begun", |b| b.lines("preparing").len() == 1)
    .await;
  bench.engine.shut_down();
  bench.plan("");
  let bench = bench.again();
  bench
    .wait_for("not prepared", |b| b.prepared() == [app.package.clone()])
    .await;
}

#[tokio::test]
async fn an_app_does_not_wait_for_the_libraries_of_another_one() {
  let bench = Bench::new();
  bench.plan("no platform, slow setup");
  let plain = bench.dropped(bench.apk()).await;
  bench
    .wait_for("no download", |b| b.downloads().len() == 1)
    .await;
  bench.engine.cancel_setup();
  assert_eq!(bench.setup_ends().await, Setup::Idle);
  bench.plan("no platform, hold libraries");
  let native = bench.dropped(bench.native('a', &["armeabi-v7a"])).await;
  bench
    .wait_for("no libraries", |b| b.downloads().len() == 3)
    .await;
  assert_eq!(bench.downloads(), [None, None, abi("armeabi-v7a")]);
  assert!(!bench.is_setting_up(&plain) && bench.is_setting_up(&native));
  bench
    .wait_for("not prepared", |b| b.prepared().len() == 1)
    .await;
  bench.engine.open(&plain.id).await.expect("open");
  bench.plan("no platform");
  assert_eq!(bench.setup_ends().await, Setup::Done);
  assert!(!bench.is_setting_up(&native));
}

#[tokio::test]
async fn a_preparation_leaves_nothing_in_the_temp_folder() {
  let bench = Bench::new();
  let app = bench.dropped(bench.apk()).await;
  bench
    .wait_for("not prepared", |b| b.prepared().len() == 1)
    .await;
  bench.plan("slow prepare");
  bench.dropped(bench.rebuilt("two")).await;
  bench
    .wait_for("not begun", |b| b.lines("preparing").len() == 2)
    .await;
  // Its data goes also when somebody ends it.
  bench.engine.remove(&app.id).await.expect("remove");
  bench.dropped(bench.apk()).await;
  bench
    .wait_for("not begun", |b| b.lines("preparing").len() == 3)
    .await;
  bench.engine.shut_down();
  let left = bench.lines("temp");
  assert_eq!(left.len(), 3);
  bench
    .wait_for("data stays", |_| {
      !left.iter().any(|file| exists(Path::new(file)))
    })
    .await;
}

// ---------------------------------------------------------------------------
// Web pages
// ---------------------------------------------------------------------------

impl Bench {
  /// The app shows a web page, and BareAPK finds no browser for it.
  async fn shows_a_page(&self, app: &App) {
    let event = json!({ "event": "needs", "what": "browser", "message": "It needs a browser." });
    self.fake(&app.id, "fake", event).await;
  }

  fn starts(&self) -> usize {
    self.seen("start").len()
  }
}

#[tokio::test]
async fn an_app_with_a_web_page_gets_a_browser_and_opens_again() {
  let bench = Bench::new();
  bench.plan("no browser");
  let app = bench.added().await;
  bench.engine.open(&app.id).await.expect("open");
  assert!(bench.downloads().is_empty(), "no page, no browser");

  bench.shows_a_page(&app).await;
  bench
    .wait_for("it does not open again", |b| b.starts() == 2)
    .await;
  let open = |app: &App| app.state == AppState::Running && !app.setting_up;
  bench.until(&app.id, "it is not open", open).await;
  assert_eq!(bench.downloads(), [None]);
  assert_eq!(bench.told_setting_up(&app.id), [false, true, false]);
  assert_eq!(bench.engine.status().await.browser_bytes, None);

  // The browser is here now, so another page changes nothing.
  bench.shows_a_page(&app).await;
  bench.wait_a_moment().await;
  assert_eq!((bench.starts(), bench.downloads().len()), (2, 1));
}

#[tokio::test]
async fn a_new_computer_gets_the_browser_with_the_android_files() {
  let bench = Bench::new();
  bench.plan("no platform, no browser");
  let status = bench.engine.status().await;
  assert_eq!(
    (status.browser_bytes, status.browser_terms.as_deref()),
    (Some(200), Some("https://terms"))
  );
  let app = bench.dropped(bench.apk()).await;
  assert_eq!(bench.setup_ends().await, Setup::Done);
  assert_eq!(bench.downloads(), [None]);
  bench.engine.open(&app.id).await.expect("open");
  bench.shows_a_page(&app).await;
  bench.wait_a_moment().await;
  assert_eq!((bench.starts(), bench.downloads().len()), (1, 1));
}

#[tokio::test]
async fn a_browser_that_did_not_come_holds_back_only_the_app_that_needs_it() {
  let bench = Bench::new();
  bench.plan("no browser, browser fails");
  let app = bench.added().await;
  bench.engine.open(&app.id).await.expect("open");
  bench.shows_a_page(&app).await;
  let is_waiting = |setup: &Setup| matches!(setup, Setup::Running { offline: true, .. });
  bench
    .wait_for("no word about the network", |b| {
      b.setups().last().is_some_and(is_waiting)
    })
    .await;
  assert!(bench.is_setting_up(&app));
  assert_eq!(bench.starts(), 1);
  let other = bench
    .engine
    .add(vec![bench.native('b', &["arm64-v8a"])], true, None);
  let other = other.await.expect("other").app;
  assert!(!other.setting_up);
  bench.engine.open(&other.id).await.expect("open other");

  bench.plan("no browser");
  bench.engine.start_setup(true, None).expect("again");
  bench
    .wait_for("it does not open again", |b| b.starts() == 3)
    .await;
  bench
    .until(&app.id, "it is not open", |a| a.state == AppState::Running)
    .await;
}

#[tokio::test]
async fn an_app_stays_closed_when_a_person_stops_the_download_of_its_browser() {
  let bench = Bench::new();
  bench.plan("no browser, slow setup");
  let app = bench.added().await;
  bench.engine.open(&app.id).await.expect("open");
  bench.shows_a_page(&app).await;
  bench.asked("setup").await;
  bench
    .until(&app.id, "it is not closed", |a| {
      a.state == AppState::Stopped
    })
    .await;
  bench.engine.cancel_setup();
  assert_eq!(bench.setup_ends().await, Setup::Idle);
  bench.wait_a_moment().await;
  assert_eq!(bench.starts(), 1);
  assert!(!bench.is_setting_up(&app));
}

#[tokio::test]
async fn a_person_is_asked_to_install_a_browser_when_setup_cannot_get_one() {
  let bench = Bench::new();
  bench.plan("no browser, no build");
  let app = bench.added().await;
  bench.engine.open(&app.id).await.expect("open");
  bench.shows_a_page(&app).await;
  let told = |b: &Bench| {
    let heard = b.ears.heard.lock().expect("ears");
    heard.iter().any(|change| {
      matches!(change, Change::Problem(problem)
        if problem.app_id.as_deref() == Some(app.id.as_str())
          && problem.failure.kind == FailureKind::BrowserMissing)
    })
  };
  bench.wait_for("nobody is told", told).await;
  assert!(bench.downloads().is_empty());
  let now = bench.engine.app(&app.id).expect("app");
  let kind = now.failure.map(|failure| failure.kind);
  assert_eq!(
    (now.state, kind),
    (AppState::Stopped, Some(FailureKind::BrowserMissing))
  );

  // They have installed one.
  bench.plan("");
  bench.engine.open(&app.id).await.expect("open again");
  let now = bench.engine.app(&app.id).expect("app");
  assert_eq!((now.state, now.failure), (AppState::Running, None));
}

#[tokio::test]
async fn an_old_browser_of_ours_is_renewed_at_the_next_start() {
  let bench = Bench::new();
  let app = bench.added().await;
  let files = bench.data().join("platforms").join("android-34");
  std::fs::create_dir_all(files).expect("platforms");
  bench.plan("old browser, browser fails");
  let bench = bench.again();
  assert_eq!(bench.setup_ends().await, Setup::Done);
  assert_eq!(bench.downloads(), [None], "one try for each start");
  bench.engine.open(&app.id).await.expect("the old one works");
}

#[tokio::test]
async fn a_part_that_a_newer_program_uses_comes_right_after_it() {
  let bench = Bench::new();
  bench.added().await;
  let files = bench.data().join("platforms").join("android-34");
  std::fs::create_dir_all(files).expect("platforms");
  assert!(bench.engine.is_ready().await);
  bench.engine.renew_files().await;
  bench.wait_a_moment().await;
  assert!(bench.downloads().is_empty(), "nothing is new");
  bench.plan("new part");
  bench.engine.renew_driver().await;
  bench.engine.renew_files().await;
  assert_eq!(bench.setup_ends().await, Setup::Done);
  assert_eq!(bench.downloads(), [None]);
}

#[tokio::test]
async fn a_part_that_a_newer_program_uses_comes_at_the_next_start() {
  let bench = Bench::new();
  let app = bench.added().await;
  let files = bench.data().join("platforms").join("android-34");
  std::fs::create_dir_all(files).expect("platforms");
  bench.plan("new part, part fails");
  let bench = bench.again();
  assert_eq!(bench.setup_ends().await, Setup::Done);
  assert_eq!(bench.downloads(), [None], "one try for each start");
  bench
    .engine
    .open(&app.id)
    .await
    .expect("apps open without it");
  bench.plan("new part");
  let bench = bench.again();
  assert_eq!(bench.setup_ends().await, Setup::Done);
  let before = bench.downloads().len();
  let bench = bench.again();
  bench.engine.open(&app.id).await.expect("open");
  bench.wait_a_moment().await;
  assert_eq!(bench.downloads().len(), before, "it is there now");
}

// ---------------------------------------------------------------------------
// Phones
// ---------------------------------------------------------------------------

impl Bench {
  async fn change_phone(&self, phone: &str, change: Value) -> phones::model::Phone {
    let change = change.as_object().expect("object").clone();
    let changed = self.engine.change_phone(phone, change).await;
    changed.expect("change")
  }

  /// What open apps got from their phone, the newest last.
  fn device_news(&self) -> Vec<Value> {
    let acts = self.seen("act").into_iter();
    acts
      .filter(|act| act["action"] == "set_device")
      .map(|act| act["arguments"]["device"].clone())
      .collect()
  }
}

#[tokio::test]
async fn an_app_starts_with_its_phone_and_hears_what_changes() {
  let bench = Bench::new();
  let app = bench.added().await;
  let phone = app.phone_id.clone();
  bench.engine.open(&app.id).await.expect("open");
  let device = bench.seen("start")[0]["device"].clone();
  assert_eq!(device["identity"]["model"], "Pixel 9");
  assert!(device["sim"]["imei"][0].is_string());

  // A live value reaches the open app, with what follows from it.
  let now = bench
    .change_phone(&phone, json!({ "battery": { "percent": 20 } }))
    .await;
  assert_eq!(
    (now.device["battery"]["percent"].clone(), now.waiting),
    (json!(20), Vec::new())
  );
  let news = bench.device_news().pop().expect("news");
  assert_eq!(news["battery"]["percent"], 20);
  assert!(
    news["battery"]["voltage_mv"].is_number() && news.as_object().expect("object").len() == 1
  );
  assert!(!bench.engine.app(&app.id).expect("app").needs_restart);

  // The model waits for the next start of the app.
  let sent = bench.device_news().len();
  let now = bench
    .change_phone(&phone, json!({ "identity": { "model": "Mine" } }))
    .await;
  assert_eq!(now.waiting, ["identity.model"]);
  assert_eq!(bench.device_news().len(), sent);
  assert!(bench.engine.app(&app.id).expect("app").needs_restart);
  bench.engine.close(&app.id).await.expect("close");
  assert!(
    bench
      .engine
      .phone(&phone)
      .expect("phone")
      .waiting
      .is_empty()
  );
  bench.engine.open(&app.id).await.expect("open");
  assert_eq!(
    bench.seen("start")[1]["device"]["identity"]["model"],
    "Mine"
  );
}

#[tokio::test]
async fn what_apps_cannot_see_yet_never_waits() {
  let bench = Bench::new();
  let app = bench.added().await;
  bench.engine.open(&app.id).await.expect("open");
  let change = json!({ "audio": { "is_headset_plugged": true } });
  let now = bench.change_phone(&app.phone_id, change).await;
  assert!(now.unseen.iter().any(|path| path == "audio"));
  assert!(now.waiting.is_empty() && bench.device_news().is_empty());
}

#[tokio::test]
async fn a_phone_that_moves_takes_its_open_apps_along() {
  let bench = Bench::new();
  let app = bench.added().await;
  bench.engine.open(&app.id).await.expect("open");
  let track = phones::model::Track::Points {
    points: vec![[52.5, 13.4], [52.6, 13.4]],
    meters_per_second: 10.0,
  };
  let phone = bench
    .engine
    .move_phone(&app.phone_id, track, 1.0, false)
    .await;
  assert!(phone.expect("move").movement.is_some());
  bench
    .wait_for("the app stays", |b| b.device_news().len() >= 2)
    .await;
  let places: Vec<f64> = bench
    .device_news()
    .iter()
    .filter_map(|news| news["place"]["latitude"].as_f64())
    .collect();
  assert!(
    places[0] >= 52.5 && places.last() > places.first(),
    "{places:?}"
  );
  let stop = phones::model::MovementAction::Stop;
  let phone = bench
    .engine
    .control_movement(&app.phone_id, stop, None)
    .await;
  let phone = phone.expect("stop");
  assert_eq!(
    (phone.movement, phone.device["place"]["speed"].clone()),
    (None, json!(0.0))
  );
  // The place is on the disk.
  let latitude = phone.device["place"]["latitude"].clone();
  let bench = bench.again();
  let phone = bench.engine.phone(&app.phone_id).expect("phone");
  assert_eq!(phone.device["place"]["latitude"], latitude);
}

#[tokio::test]
async fn an_old_app_finds_a_phone_that_runs_it() {
  let bench = Bench::new();
  let app = bench.added().await;
  let change = json!({ "network": { "kind": "none" }, "place": { "latitude": 48.85 } });
  bench.change_phone(&app.phone_id, change).await;
  let country = bench
    .engine
    .set_phone_country(&app.phone_id, "FR", None, true);
  country.await.expect("country");

  // The new phone lives where the first one does, and nothing of the app goes
  // online when the first one is offline.
  let old = bench.dropped(bench.native('a', &["armeabi-v7a"])).await;
  assert_ne!(old.phone_id, app.phone_id);
  let first = bench.engine.phone(&app.phone_id).expect("first");
  let made = bench.engine.phone(&old.phone_id).expect("made");
  assert_eq!(made.model_id, "google-pixel-6");
  for path in [
    "network.kind",
    "place.latitude",
    "region.locale",
    "sim.operator",
  ] {
    assert_eq!(
      phones::values::get(&made.device, path),
      phones::values::get(&first.device, path),
      "{path}"
    );
  }
  for path in ["identity.serial", "sim.imei", "network.wifi.mac_address"] {
    assert_ne!(
      phones::values::get(&made.device, path),
      phones::values::get(&first.device, path),
      "{path}"
    );
  }

  // The next one shares it, and an app that no phone runs gets none.
  let next = bench.dropped(bench.native('b', &["armeabi"])).await;
  assert_eq!(next.phone_id, old.phone_id);
  let file = bench.native('c', &["x86"]);
  let refused = bench.engine.add(vec![file], true, None).await;
  let refused = refused.expect_err("x86");
  assert!(refused.phone_ids.is_empty() && refused.message.contains("No model"));
  assert_eq!(bench.engine.all_phones().await.expect("phones").len(), 2);

  // That phone is offline, so it gets nothing that came to a phone online.
  let online = json!({ "network": { "kind": null } });
  bench.change_phone(&app.phone_id, online).await;
  let file = bench.native('d', &["armeabi-v7a"]);
  let near = bench
    .engine
    .add_near(vec![file], true, Some(app.phone_id.clone()));
  let third = near.await.expect("add").app;
  assert!(third.phone_id != app.phone_id && third.phone_id != old.phone_id);
}

#[tokio::test]
async fn an_app_is_once_on_each_phone_and_goes_with_it() {
  let bench = Bench::new();
  let app = bench.added().await;
  let wanted = phones::store::Wanted {
    model: "google-pixel-6".into(),
    ..phones::store::Wanted::default()
  };
  let other = bench.engine.create_phone(wanted).await.expect("phone").id;
  let on_other = bench
    .engine
    .add(vec![bench.apk()], false, Some(other.clone()))
    .await;
  let on_other = on_other.expect("add");
  assert_eq!(
    (on_other.outcome, on_other.app.phone_id.as_str()),
    (Outcome::Added, other.as_str())
  );
  assert_ne!(on_other.app.id, app.id);
  let again = bench
    .engine
    .duplicate(&app.id, Some(&other))
    .await
    .expect("there");
  assert_eq!(again.id, on_other.app.id);

  // A newer phone does not run an app of 32 bits, and the failure says where
  // it runs.
  let old = bench.native('a', &["armeabi-v7a"]);
  let refused = bench
    .engine
    .add(vec![old.clone()], false, Some(app.phone_id.clone()))
    .await;
  let refused = refused.expect_err("32 bits");
  assert_eq!(
    (refused.kind, refused.phone_ids),
    (FailureKind::WrongProcessor, vec![other.clone()])
  );
  let there = bench
    .engine
    .add(vec![old], false, Some(other.clone()))
    .await;
  let there = there.expect("add").app;
  assert!(
    bench
      .engine
      .duplicate(&there.id, Some(&app.phone_id))
      .await
      .is_err()
  );

  let messages = bench.save_something(&on_other.app);
  bench.engine.remove_phone(&other).await.expect("remove");
  assert!(!exists(&messages) && bench.engine.app(&on_other.app.id).is_err());
  assert!(bench.engine.app(&app.id).is_ok());
  assert_eq!(bench.engine.all_phones().await.expect("phones").len(), 1);

  // The last phone has a successor.
  bench
    .engine
    .remove_phone(&app.phone_id)
    .await
    .expect("remove");
  let left = bench.engine.all_phones().await.expect("phones");
  assert!(left.len() == 1 && left[0].id != app.phone_id);
  assert!(bench.engine.apps().await.expect("apps").is_empty());
}

#[tokio::test]
async fn a_second_phone_can_have_the_same_apps_without_their_data() {
  let bench = Bench::new();
  let app = bench.added().await;
  let copy = bench
    .engine
    .duplicate_phone(&app.phone_id, true)
    .await
    .expect("copy");
  let apps = bench.engine.apps().await.expect("apps");
  let phones: Vec<&str> = apps.iter().map(|app| app.phone_id.as_str()).collect();
  assert_eq!(phones, [app.phone_id.as_str(), copy.id.as_str()]);
  assert_ne!(apps[0].id, apps[1].id);
}
