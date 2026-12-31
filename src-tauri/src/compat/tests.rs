//! The engine against a fake `bareapk driver`.
//!
//! The fake is this test program itself: [`fake_driver`] is an ignored test
//! that the engine starts as its driver. It answers from the file `plan` in
//! the data folder, and does what the action `fake` tells it.

use super::apk::testing;
use super::engine::Engine;
use super::files::Folders;
use super::host::{Change, Done, Host, OnDevice};
use super::model::{
  App, AppState, Failure, FailureKind, Network, Options, Outcome, Setup, Stage, Target, Theme,
};
use super::program::{Program, Programs};
use serde_json::{Value, json};
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};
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

/// Not a test: the program that the engine starts in place of BareAPK.
#[test]
#[ignore = "the fake driver of the other tests"]
fn fake_driver() {
  let arguments: Vec<String> = std::env::args().collect();
  let Some(at) = arguments.iter().position(|a| a == "--data") else {
    return;
  };
  let data = PathBuf::from(&arguments[at + 1]);
  let plan =
    |word: &str| std::fs::read_to_string(data.join("plan")).is_ok_and(|plan| plan.contains(word));
  let platform = |installed: bool| {
    let size = (!installed).then_some(1000);
    json!({ "installed": installed, "api": 34, "abis": ["arm64-v8a"], "download_size": size })
  };
  if arguments.iter().any(|a| a == "prepare") {
    std::fs::write(data.join("prepared"), arguments.last().expect("file")).expect("prepared");
    return;
  }
  let mut sessions = 0;
  let mut setup = None;
  for line in std::io::stdin().lock().lines() {
    let request: Value = serde_json::from_str(&line.expect("line")).expect("request");
    let mut seen = std::fs::OpenOptions::new()
      .create(true)
      .append(true)
      .open(data.join("seen"))
      .expect("seen");
    writeln!(seen, "{request}").expect("write");
    let id = &request["id"];
    let params = &request["params"];
    let good = |result: Value| say(&json!({ "id": id, "result": result }));
    let bad = |kind: &str, message: &str| {
      say(&json!({ "id": id, "error": { "kind": kind, "message": message, "abi": "x86_64" } }));
    };
    let event = |app: &str, event: Value| say(&json!({ "app": app, "event": event }));
    match request["method"].as_str().expect("method") {
      "version" => good(json!("0.1.0")),
      "inspect" => match super::apk::read(&[params["apk"].as_str().expect("apk").into()]) {
        Ok(facts) => good(json!({
          "package": facts.package, "label": facts.label, "version_name": "1.5",
          "version_code": if plan("newer") { 99 } else { facts.version_code },
          "icon": plan("icon").then(png),
        })),
        Err(failure) => bad("invalid_request", &failure.message),
      },
      "platform" => good(platform(!plan("no platform"))),
      "setup" => {
        if plan("slow setup") {
          setup = Some(id.clone());
        }
        for step in [
          json!({ "event": "waiting" }),
          json!({ "event": "download", "done": 500, "total": 1000 }),
          json!({ "event": "unpack", "name": "a", "done": 1, "total": 1 }),
        ] {
          say(&json!({ "request": id, "event": step }));
        }
        if setup.is_none() {
          good(platform(true));
        }
      }
      "cancel_setup" => {
        good(json!({ "cancelled": true }));
        if let Some(setup) = setup.take() {
          let ended = json!({ "kind": "ended", "message": "stopped by the caller" });
          say(&json!({ "id": setup, "error": ended }));
        }
      }
      "start" if plan("missing abi") => bad("missing_abi", "no libraries for x86_64"),
      "start" if plan("no start") => bad("ended", "the app has crashed:\njava.lang.Error: early"),
      "start" if plan("never") => {}
      "start" => {
        sessions += 1;
        let app = sessions.to_string();
        // Events can be faster than the answer.
        event(&app, json!({ "event": "started", "package": "x" }));
        if !plan("late picture") {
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
          "show_window" if plan("no focus") => {
            bad(
              "unsupported",
              "the system did not give the window the focus",
            );
            continue;
          }
          "screenshot" | "icon" => {
            good(json!({ "png": png() }));
            continue;
          }
          _ => {}
        }
        good(json!({ "ok": true }));
      }
      _ => bad("not_found", "there is no method like this"),
    }
  }
  // The end of the input: a real driver ends its apps now.
  std::fs::write(data.join("finished"), "").expect("finished");
  std::process::exit(0);
}

// ---------------------------------------------------------------------------
// The bench
// ---------------------------------------------------------------------------

#[derive(Default)]
struct Ears {
  heard: Mutex<Vec<Change>>,
  on_device: Mutex<Vec<OnDevice>>,
}

impl Host for Ears {
  fn tell(&self, change: Change) {
    self.heard.lock().expect("ears").push(change);
  }

  fn open_on_device(&self, app: OnDevice) -> Done<'_> {
    self.on_device.lock().expect("ears").push(app);
    Box::pin(async { Ok(()) })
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
    let added = self.engine.add(vec![self.apk()]).await.expect("add");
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
async fn a_new_app_is_prepared_when_there_are_android_files() {
  let bench = Bench::new();
  let prepared = bench.folder.path().join("compat").join("prepared");
  bench.plan("no platform");
  bench.added().await;
  bench.engine.start_setup(true, None).expect("setup");
  assert_eq!(bench.setup_ends().await, Setup::Done);
  let deadline = std::time::Instant::now() + WAIT;
  while !exists(&prepared) {
    assert!(std::time::Instant::now() < deadline, "not prepared");
    tokio::time::sleep(Duration::from_millis(10)).await;
  }
  let file = std::fs::read_to_string(&prepared).expect("prepared");
  assert!(file.ends_with("base.apk"), "{file}");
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
    network: Network::Off,
    ..Options::default()
  };
  let missing = bench.engine.set_options(&app.id, options.clone()).await;
  assert_eq!(missing.expect_err("no folder").kind, FailureKind::NotFound);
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
    (&json!(false), &json!(true))
  );
  assert_eq!(start["host_notifications"], false);

  // Theme and network change at once.
  options.theme = Theme::Light;
  options.network = Network::Computer;
  let live = bench.engine.set_options(&app.id, options.clone()).await;
  assert!(!live.expect("live").needs_restart);
  let acts = bench.seen("act");
  assert!(
    acts
      .iter()
      .any(|a| a["action"] == "set_theme" && a["arguments"]["dark"] == false)
  );
  assert!(
    acts
      .iter()
      .any(|a| a["action"] == "set_network" && a["arguments"]["online"] == true)
  );

  // Sound waits for the next start.
  options.sound = true;
  let waits = bench.engine.set_options(&app.id, options.clone()).await;
  assert!(waits.expect("waits").needs_restart);
  options.sound = false;
  let same = bench.engine.set_options(&app.id, options).await;
  assert!(!same.expect("same").needs_restart);
}

#[tokio::test]
async fn a_route_that_is_gone_never_becomes_a_direct_connection() {
  let bench = Bench::new();
  let app = bench.added().await;
  let options = Options {
    network: Network::Route {
      route_id: "gone".into(),
    },
    ..Options::default()
  };
  let refused = bench.engine.set_options(&app.id, options.clone()).await;
  assert_eq!(refused.expect_err("no route").kind, FailureKind::Network);
  // It was there when it was chosen.
  bench
    .engine
    .library
    .edit(&app.id, |entry| entry.options = options.clone())
    .expect("edit");
  let failure = bench.engine.open(&app.id).await.expect_err("no route");
  assert_eq!(failure.kind, FailureKind::Network);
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
  let second = bench.engine.duplicate(&first.id).expect("duplicate");
  assert_eq!(second.name, "Label Probe 2");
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
  bench.plan("never");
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
  assert_eq!(failure.abi.as_deref(), Some("x86_64"));

  // The fake only gets arm64, so the failure stays.
  bench.plan("no platform");
  bench.engine.start_setup(true, failure.abi).expect("setup");
  assert_eq!(bench.setup_ends().await, Setup::Done);
  assert_eq!(bench.seen("setup")[0]["abi"], "x86_64");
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
  let same = bench.engine.add(vec![bench.apk()]).await.expect("same");
  assert_eq!(
    (same.outcome, same.app.id.as_str()),
    (Outcome::Exists, app.id.as_str())
  );

  bench.plan("newer, icon");
  let newer = bench.engine.add(vec![bench.apk()]).await.expect("newer");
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
    .add(vec![bench.apk()])
    .await
    .expect_err("older");
  assert!(older.message.contains("older"), "{older}");
}

#[tokio::test]
async fn a_file_that_is_no_app_and_a_missing_one_are_told_apart() {
  let bench = Bench::new();
  let text = bench.folder.path().join("letter.apk");
  std::fs::write(&text, "Dear all").expect("write");
  let refused = bench.engine.add(vec![text]).await.expect_err("text");
  assert_eq!(refused.kind, FailureKind::NotAnApp);
  let gone = bench.engine.add(vec!["/gone.apk".into()]).await;
  assert_eq!(gone.expect_err("gone").kind, FailureKind::NotFound);
  assert_eq!(bench.engine.apps().await.expect("apps"), []);
}

#[tokio::test]
async fn removing_an_entry_takes_its_data_and_the_last_one_takes_the_app() {
  let bench = Bench::new();
  let first = bench.added().await;
  let second = bench.engine.duplicate(&first.id).expect("duplicate");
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
async fn an_app_for_an_emulator_goes_there() {
  let bench = Bench::new();
  let app = bench.added().await;
  let options = Options {
    target: Target::Device {
      device_id: "pixel".into(),
    },
    ..Options::default()
  };
  bench
    .engine
    .set_options(&app.id, options)
    .await
    .expect("options");
  bench.engine.open(&app.id).await.expect("open");
  let sent = bench
    .ears
    .on_device
    .lock()
    .expect("ears")
    .pop()
    .expect("sent");
  assert_eq!(
    (sent.device_id.as_str(), &sent.package),
    ("pixel", &app.package)
  );
  assert!(sent.files[0].is_file());
  let app = bench.engine.app(&app.id).expect("app");
  assert_eq!(app.state, AppState::Stopped);
  assert!(app.last_opened_at.is_some() && app.failure.is_none());
  assert!(bench.seen("start").is_empty());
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
