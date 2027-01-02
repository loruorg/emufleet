//! The engine with the real BareAPK and real apps, on a computer with a
//! display (`xvfb-run -a` makes one on Linux). By hand:
//!
//! ```sh
//! EMUFLEET_TEST_BAREAPK=/path/bareapk EMUFLEET_TEST_ANDROID=/path/android-34 \
//! EMUFLEET_TEST_APPS=/folder/with/apks EMUFLEET_TEST_OUT=/tmp/out \
//!   cargo test --lib compat::real -- --ignored --nocapture
//! ```
//!
//! No app gets a network. `EMUFLEET_TEST_OUT` gets a picture of each app.

mod reader;

use super::apk;
use super::engine::Engine;
use super::files::Folders;
use super::host::{Change, Host};
use super::model::{App, AppState, Failure, FailureKind, Outcome, Setup, Stage};
use super::program::{Program, Programs};
use crate::egress::model::ProxyInput;
use crate::egress::{service, testing};
use crate::phones::catalog::Model;
use crate::phones::model::Route;
use crate::phones::store::{Phones, Wanted};
use crate::phones::values;
use futures_util::StreamExt;
use futures_util::future::{join_all, try_join_all};
use serde_json::{Value, json};
#[cfg(unix)]
use std::os::unix::fs::symlink as link;
#[cfg(windows)]
use std::os::windows::fs::symlink_dir as link;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Apps that are tested at the same time.
const LANES: usize = 4;
/// In the shared storage, which belongs to the data of an entry too. The
/// shell may not write to the private folder of an app.
const MARK: &str = "/sdcard/emufleet-mark";

fn folder(name: &str) -> PathBuf {
  std::env::var_os(name).map_or_else(|| panic!("set {name}"), PathBuf::from)
}

fn apks() -> Vec<PathBuf> {
  let mut all: Vec<PathBuf> = std::fs::read_dir(folder("EMUFLEET_TEST_APPS"))
    .expect("apps")
    .flatten()
    .map(|entry| entry.path())
    .filter(|path| path.extension().is_some_and(|kind| kind == "apk"))
    .collect();
  all.sort();
  all
}

/// An engine with an empty library and the Android files in place.
fn engine(name: &str) -> (Arc<Engine>, PathBuf) {
  let out = folder("EMUFLEET_TEST_OUT").join(name);
  let _ = std::fs::remove_dir_all(&out);
  let root = out.join("compat");
  std::fs::create_dir_all(root.join("platforms")).expect("folder");
  let android = folder("EMUFLEET_TEST_ANDROID");
  link(android, root.join("platforms").join("android-34")).expect("link");
  (engine_on(&out), out)
}

/// What the program says, or `EMUFLEET_TEST_VERSION` for a build between two releases.
fn version_of(program: &Path) -> String {
  let named = std::env::var("EMUFLEET_TEST_VERSION").unwrap_or_default();
  if !named.is_empty() {
    return named;
  }
  let said = std::process::Command::new(program)
    .arg("--version")
    .output()
    .expect("the version of BareAPK");
  let said = String::from_utf8_lossy(&said.stdout).into_owned();
  said
    .split_whitespace()
    .last()
    .unwrap_or_default()
    .to_string()
}

/// An engine with the library that is there.
fn engine_on(out: &Path) -> Arc<Engine> {
  let path = folder("EMUFLEET_TEST_BAREAPK");
  let program = Program {
    version: version_of(&path),
    path,
    arguments: Vec::new(),
  };
  let folders = Folders::new(out.join("compat"));
  Engine::new(folders, Programs::Fixed(program))
}

fn said(what: &str) -> impl FnOnce(Failure) -> String + '_ {
  move |failure| {
    format!(
      "{what}: {failure} {}",
      failure.detail.clone().unwrap_or_default()
    )
  }
}

fn check(is_true: bool, what: &str) -> Result<(), String> {
  is_true.then_some(()).ok_or_else(|| what.to_string())
}

async fn shell(engine: &Engine, app: &App, command: &str) -> Result<String, String> {
  let answer = engine
    .act(&app.id, "shell", json!({ "command": command }))
    .await
    .map_err(said("shell"))?;
  Ok(match answer {
    Value::String(text) => text,
    other => other.to_string(),
  })
}

/// A person drops an app. Its first start is prepared while the test goes on.
async fn add_offline(engine: &Arc<Engine>, file: &Path) -> Result<App, String> {
  let added = engine
    .add(vec![file.to_path_buf()], true, None)
    .await
    .map_err(said("add"))?;
  connect(engine, &added.app, json!("none")).await;
  engine.app(&added.app.id).map_err(said("app"))
}

/// Connect the phone of an app with a kind of network. Null: with its own.
async fn connect(engine: &Arc<Engine>, app: &App, kind: Value) {
  let change = json!({ "network": { "kind": kind } });
  let change = change.as_object().expect("object").clone();
  let changed = engine.change_phone(&app.phone_id, change).await;
  changed.expect("the network of the phone");
}

async fn picture(engine: &Engine, app: &App, to: &Path) -> Result<(), String> {
  // Some apps never stop drawing.
  let quiet = json!({ "quiet_ms": 400, "timeout_ms": 6000 });
  let _ = engine.act(&app.id, "wait_for_idle", quiet).await;
  let png = engine.picture(&app.id).await.map_err(|failure| {
    let why = engine.app(&app.id).ok().and_then(|app| app.failure);
    format!("picture: {failure}, and the app says {why:?}")
  })?;
  std::fs::write(to, png).map_err(|error| error.to_string())
}

/// Everything a person does with one app.
async fn live_with(engine: &Arc<Engine>, out: &Path, file: &Path) -> Result<String, String> {
  let began = Instant::now();
  let own = apk::read(&[file.to_path_buf()]).map_err(said("own reader"))?;
  let app = add_offline(engine, file).await?;
  check(
    own.package == app.package && own.version_code == app.version_code,
    &format!("the own reader says {own:?}, BareAPK {app:?}"),
  )?;
  let names = if own.label == app.name && own.version == app.version {
    String::new()
  } else {
    format!(
      " [{} {} / {} {}]",
      own.label, own.version, app.name, app.version
    )
  };

  let opening = Instant::now();
  engine.open(&app.id).await.map_err(said("open"))?;
  let opened = opening.elapsed();
  check(
    engine.app(&app.id).map_err(said("app"))?.state == AppState::Running,
    "not running",
  )?;
  picture(engine, &app, &out.join(format!("{}.png", app.package))).await?;
  let mark = format!("echo kept > {MARK}; cat {MARK}");
  let wrote = shell(engine, &app, &mark).await?;
  check(wrote.contains("kept"), &format!("no mark: {wrote}"))?;
  let closing = Instant::now();
  engine.close(&app.id).await.map_err(said("close"))?;
  let closed = closing.elapsed();
  let after = engine.app(&app.id).map_err(said("app"))?;
  check(after.state == AppState::Stopped, "not stopped")?;
  check(
    after.failure.is_none(),
    &format!("a failure after a close: {:?}", after.failure),
  )?;

  engine.open(&app.id).await.map_err(said("open again"))?;
  let kept = shell(engine, &app, &format!("cat {MARK}")).await?;
  check(kept.contains("kept"), &format!("the data is gone: {kept}"))?;

  // A second copy beside the first, with data of its own.
  let copy = engine
    .duplicate(&app.id, None)
    .await
    .map_err(said("duplicate"))?;
  engine.open(&copy.id).await.map_err(said("open the copy"))?;
  let empty = shell(engine, &copy, &format!("cat {MARK}")).await?;
  check(
    !empty.contains("kept"),
    "the copy sees the data of the first",
  )?;
  check(
    engine.app(&app.id).map_err(said("app"))?.state == AppState::Running,
    "the first one ended when the copy opened",
  )?;
  let root = out.join("compat");
  engine
    .remove(&copy.id)
    .await
    .map_err(said("remove the copy"))?;
  check(
    engine.app(&app.id).is_ok(),
    "the first one went with its copy",
  )?;
  engine.remove(&app.id).await.map_err(said("remove"))?;
  for area in ["apps", "profiles"] {
    check(
      !root.join(area).join(&app.package).exists(),
      &format!("{area} stay"),
    )?;
  }
  Ok(format!(
    "open {:>5} ms, close {:>4} ms, all {:>4.1} s{names}",
    opened.as_millis(),
    closed.as_millis(),
    began.elapsed().as_secs_f32()
  ))
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs BareAPK, its Android files, apps and a display"]
async fn every_app_can_be_added_opened_kept_doubled_and_removed() {
  let (engine, out) = engine("every");
  let files = apks();
  let results: Vec<(String, Result<String, String>)> = futures_util::stream::iter(&files)
    .map(|file| {
      let (engine, out) = (engine.clone(), out.clone());
      async move { (apk::file_name(file), live_with(&engine, &out, file).await) }
    })
    .buffer_unordered(LANES)
    .collect()
    .await;
  let mut faults = 0;
  for (name, result) in &results {
    match result {
      Ok(good) => println!("ok    {name}: {good}"),
      Err(bad) => {
        faults += 1;
        println!(
          "FAULT {name}: {}",
          bad.chars().take(1500).collect::<String>()
        );
      }
    }
  }
  println!(
    "{} apps, {faults} faults, pictures in {}",
    results.len(),
    out.display()
  );
  let library = engine.apps().await.expect("apps");
  // Nothing of an app may write its data once more.
  tokio::time::sleep(Duration::from_secs(10)).await;
  let profiles = std::fs::read_dir(out.join("compat").join("profiles"));
  let left: Vec<_> = profiles
    .expect("profiles")
    .flatten()
    .map(|entry| entry.file_name())
    .collect();
  engine.shut_down();
  assert!(left.is_empty(), "data came back: {left:?}");
  assert_eq!(faults, 0);
  assert_eq!(library, []);
}

/// Sessions that were started from this folder and still run.
fn sessions() -> Vec<u32> {
  let here = std::env::current_dir().ok();
  std::fs::read_dir("/proc")
    .expect("proc")
    .flatten()
    .filter(|entry| {
      let command = std::fs::read(entry.path().join("cmdline")).unwrap_or_default();
      let is_session = command
        .split(|byte| *byte == 0)
        .any(|part| part == b"session");
      is_session && std::fs::read_link(entry.path().join("cwd")).ok() == here
    })
    .filter_map(|entry| entry.file_name().to_str()?.parse().ok())
    .collect()
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs BareAPK, its Android files, apps and a display"]
async fn eight_apps_run_at_once_and_survive_what_happens_to_the_driver() {
  let (engine, out) = engine("eight");
  let files: Vec<PathBuf> = apks().into_iter().skip(8).take(8).collect();
  let began = Instant::now();
  let mut apps = Vec::new();
  for file in &files {
    apps.push(add_offline(&engine, file).await.expect("add"));
  }
  println!("eight apps are added after {:?}", began.elapsed());
  let open_all = || try_join_all(apps.iter().map(|app| engine.open(&app.id)));
  let began = Instant::now();
  open_all().await.expect("open eight");
  println!("eight apps are open after {:?}", began.elapsed());
  assert_eq!(engine.open_count(), 8);
  for result in join_all(apps.iter().map(|app| {
    let to = out.join(format!("{}.png", app.package));
    let engine = engine.clone();
    async move { picture(&engine, app, &to).await }
  }))
  .await
  {
    result.expect("picture");
  }
  let before = sessions().len();
  assert!(before >= 8, "{before} sessions");

  let killed = Instant::now();
  engine.kill_driver();
  let deadline = Instant::now() + Duration::from_secs(10);
  while engine.open_count() > 0 {
    assert!(
      Instant::now() < deadline,
      "{} apps still count as open",
      engine.open_count()
    );
    tokio::time::sleep(Duration::from_millis(20)).await;
  }
  println!(
    "all have ended {:?} after a kill of the driver",
    killed.elapsed()
  );
  for app in &apps {
    let app = engine.app(&app.id).expect("app");
    assert_eq!(app.state, AppState::Stopped);
    assert_eq!(app.failure.expect("failure").kind, FailureKind::Other);
  }
  while sessions().len() + 8 > before {
    if Instant::now() > deadline {
      for session in sessions() {
        let read = |file: &str| std::fs::read_to_string(format!("/proc/{session}/{file}"));
        let state = read("status").unwrap_or_default();
        let state = state
          .lines()
          .find(|line| line.starts_with("State"))
          .unwrap_or("");
        println!("{session}: {state} {:?}", read("wchan"));
      }
    }
    assert!(
      Instant::now() < deadline,
      "{} sessions outlive the driver",
      sessions().len()
    );
    tokio::time::sleep(Duration::from_millis(50)).await;
  }

  println!("no session is left {:?} after the kill", killed.elapsed());

  open_all().await.expect("open eight again");
  assert!(
    apps
      .iter()
      .all(|app| engine.app(&app.id).is_ok_and(|app| app.failure.is_none()))
  );
  let flushing = Instant::now();
  let library = engine.library.clone();
  tokio::task::spawn_blocking(move || library.flush())
    .await
    .expect("flush");
  println!("the library is written after {:?}", flushing.elapsed());
  let began = Instant::now();
  let quitter = engine.clone();
  tokio::task::spawn_blocking(move || quitter.shut_down())
    .await
    .expect("quit");
  println!("eight apps are closed after {:?}", began.elapsed());
  // The limits of a quit: 6 s for the apps and 2 s for the list.
  assert!(began.elapsed() < Duration::from_secs(9));
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs BareAPK, its Android files, apps and a display"]
async fn bad_files_archives_and_crashes_are_told_in_plain_words() {
  let (engine, out) = engine("bad");
  let text = out.join("letter.apk");
  std::fs::write(&text, "Dear all").expect("write");
  let refused = engine.add(vec![text], false, None).await.expect_err("text");
  println!("no APK: {refused}");
  assert_eq!(refused.kind, FailureKind::NotAnApp);

  let file = apks()
    .into_iter()
    .find(|file| apk::file_name(file).contains("circuittraining"))
    .expect("app");
  let bytes = std::fs::read(&file).expect("read");
  let archive = apk::testing::zip(
    &out.join("training.apks"),
    &[("toc.pb", b"x"), ("splits/base-master.apk", &bytes)],
  );
  let app = add_offline(&engine, &archive).await.expect("archive");
  engine.open(&app.id).await.expect("open the archive");
  picture(&engine, &app, &out.join("archive.png"))
    .await
    .expect("picture");
  let same = engine
    .add(vec![archive], false, None)
    .await
    .expect("the archive again");
  assert_eq!(same.outcome, Outcome::Exists);

  for session in sessions() {
    let killed = std::process::Command::new("kill")
      .args(["-KILL", &session.to_string()])
      .status();
    assert!(killed.is_ok_and(|status| status.success()));
  }
  let deadline = Instant::now() + Duration::from_secs(10);
  while engine.app(&app.id).expect("app").state != AppState::Stopped {
    assert!(Instant::now() < deadline, "the app goes on after a crash");
    tokio::time::sleep(Duration::from_millis(20)).await;
  }
  let failure = engine.app(&app.id).expect("app").failure.expect("failure");
  println!("a crash: {failure:?}");
  assert_eq!(failure.kind, FailureKind::Crashed);
  assert!(failure.detail.is_some());
  engine.open(&app.id).await.expect("open after a crash");
  assert_eq!(engine.app(&app.id).expect("app").failure, None);
  engine.shut_down();
}

/// Hears how setup goes.
#[derive(Default)]
struct Ears(std::sync::Mutex<Vec<Setup>>);

impl Host for Ears {
  fn tell(&self, change: Change) {
    if let Change::Setup(setup) = change {
      self.0.lock().expect("ears").push(setup);
    }
  }
}

impl Ears {
  /// Bytes of the first and of the last step of a download.
  fn downloaded(&self) -> Option<(u64, u64)> {
    let heard = self.0.lock().expect("ears");
    let mut steps = heard.iter().filter_map(|setup| match setup {
      Setup::Running {
        stage: Stage::Download,
        done,
        ..
      } => Some(*done),
      _ => None,
    });
    let first = steps.next()?;
    Some((first, steps.next_back().unwrap_or(first)))
  }

  async fn end(&self, limit: Duration) -> Setup {
    let deadline = Instant::now() + limit;
    let mut said = Instant::now();
    loop {
      let last = self.0.lock().expect("ears").last().cloned();
      match last {
        Some(setup) if !matches!(setup, Setup::Running { .. }) => return setup,
        last if said.elapsed() > Duration::from_secs(15) => {
          said = Instant::now();
          println!("{last:?}");
        }
        _ => {}
      }
      assert!(Instant::now() < deadline, "setup takes too long");
      tokio::time::sleep(Duration::from_millis(50)).await;
    }
  }
}

/// A person drops an app. Nobody asks for anything else.
async fn drop_offline(engine: &Arc<Engine>, name: &str) -> App {
  let file = apks()
    .into_iter()
    .find(|file| apk::file_name(file).contains(name))
    .expect("app");
  let app = add_offline(engine, &file).await.expect("drop");
  println!("{} is setting up: {}", app.name, app.setting_up);
  app
}

/// Wait until this many bytes are there.
async fn download_to(ears: &Ears, bytes: u64) {
  let deadline = Instant::now() + Duration::from_secs(900);
  while ears.downloaded().is_none_or(|(_, done)| done < bytes) {
    let last = ears.0.lock().expect("ears").last().cloned();
    assert!(!matches!(last, Some(Setup::Failed { .. })), "{last:?}");
    assert!(Instant::now() < deadline, "no download: {last:?}");
    tokio::time::sleep(Duration::from_millis(50)).await;
  }
}

/// Downloads 1.4 GB from Google.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs BareAPK, two apps, a display and 1.4 GB from Google"]
async fn dropped_apps_are_set_up_through_a_stop_and_a_quit() {
  let (engine, out) = engine("setup");
  let link = out.join("compat").join("platforms").join("android-34");
  std::fs::remove_file(link).expect("start without the Android files");
  let ears = Arc::new(Ears::default());
  engine.bind(ears.clone());
  assert!(!engine.status().await.ready);
  let first = drop_offline(&engine, "jquarks").await;
  assert!(first.setting_up);
  let early = engine.open(&first.id).await.expect_err("not ready");
  assert_eq!(early.kind, FailureKind::SetupNeeded);
  download_to(&ears, 50 << 20).await;
  engine.cancel_setup();
  assert_eq!(ears.end(Duration::from_secs(20)).await, Setup::Idle);
  assert!(!engine.app(&first.id).expect("app").setting_up);
  let (_, stopped) = ears.downloaded().expect("download");
  println!("a person has stopped it at {} MB", stopped >> 20);

  // It has code for 32 bits only.
  ears.0.lock().expect("ears").clear();
  let second = drop_offline(&engine, "lobstersapp").await;
  assert!(second.setting_up && engine.app(&first.id).expect("app").setting_up);
  download_to(&ears, 90 << 20).await;
  let (again, quit) = ears.downloaded().expect("download");
  println!("went on at {} MB, quit at {} MB", again >> 20, quit >> 20);
  assert!(again + (8 << 20) >= stopped, "the download began again");
  let quitter = engine.clone();
  tokio::task::spawn_blocking(move || quitter.shut_down())
    .await
    .expect("quit");

  let next = engine_on(&out);
  let ears = Arc::new(Ears::default());
  let began = Instant::now();
  next.bind(ears.clone());
  let end = ears.end(Duration::from_secs(3600)).await;
  let (again, _) = ears.downloaded().expect("download");
  println!(
    "the next start went on at {} MB and was done after {:?}: {end:?}",
    again >> 20,
    began.elapsed()
  );
  assert_eq!(end, Setup::Done);
  assert!(again + (8 << 20) >= quit, "the download began again");
  let status = next.status().await;
  println!("after: {status:?}");
  assert!(status.ready && status.abis.iter().any(|abi| abi == "armeabi-v7a"));

  let deadline = Instant::now() + Duration::from_secs(400);
  while !next.library.packages().iter().all(|app| app.prepared) {
    assert!(Instant::now() < deadline, "the apps are not prepared");
    tokio::time::sleep(Duration::from_millis(100)).await;
  }
  println!("both are prepared after {:?}", began.elapsed());
  for app in [&first, &second] {
    let known = next.app(&app.id).expect("app");
    assert!(!known.setting_up && known.failure.is_none(), "{known:?}");
    let opening = Instant::now();
    next.open(&app.id).await.expect("open");
    println!("{} opens in {:?}", app.name, opening.elapsed());
    let file = format!("setup-{}.png", app.package);
    picture(&next, app, &out.join(file)).await.expect("picture");
  }
  next.shut_down();
}

/// The browser among the test apps: it opens any address.
fn browser() -> PathBuf {
  apks()
    .into_iter()
    .find(|file| apk::file_name(file).contains("jquarks"))
    .expect("the browser app")
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs BareAPK, its Android files, apps and a display"]
async fn a_route_carries_an_app_and_nothing_goes_around_it() {
  let (engine, _out) = engine("route");
  // Every server is on this computer. Only the proxy knows the name.
  let origin = testing::origin("hello").await;
  let proxy = testing::socks5(Some(testing::Login::new("user", "secret"))).await;
  let save = |name: &str, addr: std::net::SocketAddr| {
    let input = ProxyInput {
      name: Some(name.to_string()),
      link: Some(format!("socks5://user:secret@{addr}")),
      ..ProxyInput::default()
    };
    async move { service::save_proxy(input).await.expect("save the route").id }
  };
  let good = save("good", proxy.addr).await;
  let dead = save("dead", testing::closed_port()).await;
  let port = origin.addr.port();
  let has = |path: &str| {
    let seen = origin.seen.lock().expect("seen");
    seen.iter().any(|request| request.path == path)
  };
  let set_route = async |app: &App, id: &str| {
    let route = Route::Route {
      route_id: id.to_string(),
    };
    let set = engine.set_phone_route(&app.phone_id, route, false).await;
    set.expect("route");
    connect(&engine, app, Value::Null).await;
    assert!(!engine.app(&app.id).expect("app").needs_restart);
  };
  let visit = async |id: &str, path: &str| {
    let url = format!("http://hello.test:{port}{path}");
    let arguments = json!({ "url": url });
    engine
      .act(id, "open_url", arguments)
      .await
      .expect("open_url");
    let deadline = Instant::now() + Duration::from_secs(8);
    while !has(path) && Instant::now() < deadline {
      tokio::time::sleep(Duration::from_millis(50)).await;
    }
  };

  let app = add_offline(&engine, &browser()).await.expect("add");
  let page = format!("hello.test:{port}");
  // It starts on the route, or offline and gets the route while it runs. Its
  // pages have to follow both ways.
  for round in 0..2 {
    let path = |name: &str| format!("/{round}-{name}");
    if round == 0 {
      set_route(&app, &good).await;
    } else {
      connect(&engine, &app, json!("none")).await;
    }
    engine.open(&app.id).await.expect("open");
    if round == 1 {
      visit(&app.id, &path("early")).await;
      assert!(
        !has(&path("early")),
        "an app that is offline reached a server"
      );
      set_route(&app, &good).await;
    }
    visit(&app.id, &path("first")).await;
    assert!(
      has(&path("first")),
      "the page did not come through the route"
    );
    // An address would mean that the name was looked up around the route.
    assert!(proxy.targets().contains(&page), "{:?}", proxy.targets());

    connect(&engine, &app, json!("none")).await;
    visit(&app.id, &path("offline")).await;
    assert!(
      !has(&path("offline")),
      "an app that is offline reached a server"
    );
    set_route(&app, &dead).await;
    visit(&app.id, &path("dead")).await;
    assert!(
      !has(&path("dead")),
      "a dead route became a direct connection"
    );
    set_route(&app, &good).await;
    visit(&app.id, &path("again")).await;
    assert!(has(&path("again")), "the route did not come back");
    engine.close(&app.id).await.expect("close");
  }
  println!("the route carried {:?}", proxy.targets());
  engine.shut_down();
}

/// On a file system of its own: `unshare -rm sh -c 'mount -t tmpfs -o
/// size=40m none /tmp/small && EMUFLEET_TEST_OUT=/tmp/small ...'`.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs apps and a disk that is almost full"]
async fn a_full_disk_is_named_and_leaves_nothing_behind() {
  let root = folder("EMUFLEET_TEST_OUT").join("compat");
  let programs = Programs::Managed(root.join("program"));
  let engine = Engine::new(Folders::new(root.clone()), programs);
  let full = engine
    .add(vec![browser()], false, None)
    .await
    .expect_err("full");
  println!("a full disk: {full} {:?}", full.detail);
  assert_eq!(full.kind, FailureKind::DiskSpace);
  assert_eq!(engine.apps().await.expect("apps"), []);
  let left = std::fs::read_dir(root.join("apps")).map_or(0, Iterator::count);
  assert_eq!(left, 0);
}

/// `EMUFLEET_TEST_FORGED` is a newer version of the app `volumeicon` that
/// somebody else has signed.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs BareAPK, its Android files, a forged app and a display"]
async fn somebody_else_cannot_update_a_real_app() {
  let (engine, _out) = engine("maker");
  let forged = folder("EMUFLEET_TEST_FORGED");
  let real = apks()
    .into_iter()
    .find(|file| apk::file_name(file).contains("volumeicon"))
    .expect("app");
  let app = add_offline(&engine, &real).await.expect("add");
  let signers = engine.library.packages()[0].signers.clone();
  println!("the maker is {signers:?}");
  assert!(signers.is_some_and(|signers| !signers.is_empty()));
  engine.open(&app.id).await.expect("open");
  engine.close(&app.id).await.expect("close");
  let refused = engine
    .add(vec![forged.clone()], false, None)
    .await
    .expect_err("it would get the data of the real app");
  println!("the forged update: {refused}");
  assert!(refused.message.contains("another maker"));
  assert_eq!(
    engine.app(&app.id).expect("app").version_code,
    app.version_code
  );
  // Without the real one it is an app like any other.
  engine.remove(&app.id).await.expect("remove");
  let added = engine
    .add(vec![forged], false, None)
    .await
    .expect("add the forged one");
  assert_eq!(added.outcome, Outcome::Added);
  engine.shut_down();
}

/// `EMUFLEET_TEST_BUILDS` has `one.apk` and `two.apk`: one version of an app,
/// with one key and the same length. `assets/build` is not compressed and has
/// `emufleet-build-one` or `emufleet-build-two`.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs BareAPK, its Android files, two builds of an app and a display"]
async fn another_build_of_the_same_version_replaces_a_real_app() {
  let (engine, out) = engine("builds");
  let [one, two] = ["one.apk", "two.apk"].map(|name| folder("EMUFLEET_TEST_BUILDS").join(name));
  let app = add_offline(&engine, &one).await.expect("add");
  // What the app itself reads from its files.
  let build = format!(
    "p=$(pm path {}); echo $p; grep -ao 'emufleet-build-[a-z]*' ${{p#package:}}",
    app.package
  );
  engine.open(&app.id).await.expect("open");
  let wrote = shell(&engine, &app, &format!("echo kept > {MARK}; {build}")).await;
  println!("the first build: {wrote:?}");
  assert!(wrote.expect("shell").contains("emufleet-build-one"));

  let updated = engine
    .add(vec![two.clone()], false, None)
    .await
    .expect("update");
  assert_eq!(updated.outcome, Outcome::Updated);
  assert_eq!(updated.app.state, AppState::Running);
  assert!(updated.app.needs_restart);
  let still = shell(&engine, &app, &build).await.expect("shell");
  println!("the open window: {still:?}");
  assert!(still.contains("emufleet-build-one"));
  picture(&engine, &app, &out.join("open.png"))
    .await
    .expect("the open window works");

  engine.close(&app.id).await.expect("close");
  let opening = Instant::now();
  engine.open(&app.id).await.expect("open again");
  println!("the second build opens in {:?}", opening.elapsed());
  let now = shell(&engine, &app, &format!("cat {MARK}; {build}")).await;
  println!("after a new start: {now:?}");
  let now = now.expect("shell");
  assert!(now.contains("kept") && now.contains("emufleet-build-two"));
  assert!(!engine.app(&app.id).expect("app").needs_restart);
  picture(&engine, &app, &out.join("again.png"))
    .await
    .expect("picture");
  let same = engine
    .add(vec![two], false, None)
    .await
    .expect("the same again");
  assert_eq!(same.outcome, Outcome::Exists);

  engine.close(&app.id).await.expect("close");
  let folders = out.join("compat").join("apps").join(&app.package);
  let deadline = Instant::now() + Duration::from_secs(20);
  while std::fs::read_dir(&folders).expect("builds").count() > 1 {
    assert!(Instant::now() < deadline, "the old build stays");
    tokio::time::sleep(Duration::from_millis(50)).await;
  }
  engine.shut_down();
}

// ---------------------------------------------------------------------------
// Phones
// ---------------------------------------------------------------------------

/// One phone of each of three makers, with three graphics chips.
const MAKERS: [&str; 3] = ["google-pixel-8", "samsung-galaxy-s24", "xiaomi-14"];

/// The same value, with the small error that a 32-bit number brings.
fn is_same(given: &Value, shown: &Value) -> bool {
  match (given, shown) {
    (Value::Number(a), Value::Number(b)) => {
      let (a, b) = (
        a.as_f64().unwrap_or_default(),
        b.as_f64().unwrap_or_default(),
      );
      (a - b).abs() <= a.abs().max(1.0) * 1e-6
    }
    (Value::Array(a), Value::Array(b)) => {
      a.len() == b.len() && a.iter().zip(b).all(|(a, b)| is_same(a, b))
    }
    // What BareAPK adds to an entry is no contradiction.
    (Value::Object(a), Value::Object(b)) => a
      .iter()
      .all(|(name, value)| b.get(name).is_some_and(|shown| is_same(value, shown))),
    (a, b) => a == b,
  }
}

/// The paths that BareAPK takes and does not show to apps yet.
fn not_supported(answer: &Value) -> Vec<String> {
  let all = answer["not_supported"].as_array().into_iter().flatten();
  all
    .filter_map(|path| Some(path.as_str()?.strip_prefix("device.")?.to_string()))
    .collect()
}

/// What an app sees that is not what its phone has, as far as BareAPK shows it.
async fn misses(engine: &Engine, app: &App) -> Vec<String> {
  let phone = engine.phone(&app.phone_id).expect("phone").device;
  let answer = engine.act(&app.id, "get_device", json!({})).await;
  let answer = answer.expect("get_device");
  let open = not_supported(&answer);
  let given = super::calls::device(&phone);
  let shown = answer["device"].as_object().expect("device");
  values::paths(&given)
    .into_iter()
    .filter(|path| !values::is_listed(&open, path))
    .filter_map(|path| {
      let given = values::get(&given, &path)?;
      let shown = values::get(shown, &path).unwrap_or(&Value::Null);
      (!given.is_null() && !is_same(given, shown)).then(|| format!("{path}: {given} -> {shown}"))
    })
    .collect()
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs BareAPK, its Android files, an app and a display"]
async fn an_app_sees_the_phone_of_each_maker_and_its_changes() {
  let (engine, _out) = engine("phones");
  let apk = apks().into_iter().next().expect("an app");
  let mut wrong = Vec::new();
  for model in MAKERS {
    let wanted = Wanted {
      model: model.into(),
      country: Some("DE".into()),
      ..Wanted::default()
    };
    let phone = engine.create_phone(wanted).await.expect("phone");
    let added = engine.add(vec![apk.clone()], true, Some(phone.id.clone()));
    let app = added.await.expect("add").app;
    engine.open(&app.id).await.expect("open");
    let list = |when: &str, all: Vec<String>| {
      let line = move |miss: String| format!("{model}, {when}: {miss}");
      all.into_iter().map(line).collect::<Vec<_>>()
    };
    wrong.extend(list("at the start", misses(&engine, &app).await));
    let wanted = phone.device["identity"]["model"].as_str().expect("model");
    let said = shell(&engine, &app, "getprop ro.product.model").await;
    let said: Value = serde_json::from_str(&said.expect("getprop")).expect("json");
    assert_eq!(said["output"].as_str().map(str::trim), Some(wanted));

    let change = json!({
      "battery": { "percent": 11, "plugged": "usb" },
      "place": { "latitude": 48.137, "longitude": 11.575, "speed": 3.5, "bearing": 90 },
      "network": { "kind": "mobile", "mobile": { "signal_dbm": -101 } },
      "region": { "locale": "fr-FR", "time_zone": "Europe/Paris" },
      "screen": { "brightness": 200 },
    });
    let change = change.as_object().expect("object").clone();
    let phone = engine
      .change_phone(&phone.id, change)
      .await
      .expect("change");
    assert!(phone.waiting.is_empty(), "{model}: {:?}", phone.waiting);
    wrong.extend(list("after a change", misses(&engine, &app).await));
    engine.close(&app.id).await.expect("close");
  }
  engine.shut_down();
  println!("{}", wrong.join("\n"));
  assert!(wrong.is_empty(), "{} values differ", wrong.len());
}

/// Writes a phone of each model as `start` takes it, to start an app on all of
/// them without EmuFleet.
#[test]
#[ignore = "writes files into EMUFLEET_TEST_OUT"]
fn phones_as_bareapk_takes_them() {
  let out = folder("EMUFLEET_TEST_OUT").join("phones");
  std::fs::create_dir_all(&out).expect("folder");
  let phones = Phones::open(&out.join("store"));
  for model in Model::all() {
    let wanted = Wanted {
      model: model.id.clone(),
      country: Some("DE".into()),
      ..Wanted::default()
    };
    let phone = phones.create(wanted).expect("phone").device();
    let text = serde_json::to_string_pretty(&super::calls::device(&phone)).expect("json");
    std::fs::write(out.join(format!("{}.json", model.id)), text).expect("write");
  }
}
