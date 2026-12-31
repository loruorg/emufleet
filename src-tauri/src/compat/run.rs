//! Open and close an app, follow it while it runs, and change its options.

use super::apk;
use super::browser::BROWSER;
use super::calls::{self, Ended, Event, Start};
use super::driver::{Driver, Events};
use super::engine::{Engine, blocking};
use super::host::{Change, OnDevice};
use super::library::Found;
use super::live::{Closing, End, Opening, RunsWith};
use super::model::{App, AppState, Failure, FailureKind, Network, Options, Problem, Target, Theme};
use super::route;
use crate::capture::history::{self, CaptureEntry};
use crate::capture::{self, NamePlan};
use futures_util::future::BoxFuture;
use serde_json::Value;
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// An app that draws nothing this long after its start still counts as
/// running. Its window is there.
const SHOWN_AFTER: Duration = Duration::from_secs(5);
/// How long a request waits for an app that is closing.
const CLOSE_LIMIT: Duration = Duration::from_secs(if cfg!(test) { 1 } else { 10 });
/// The event of an end comes together with the answer of a stop.
const LAST_EVENT: Duration = Duration::from_secs(2);
/// How long a start tries again while the data of the app is in use.
const DATA_LIMIT: Duration = Duration::from_secs(20);
const DATA_AGAIN: Duration = Duration::from_millis(300);
/// Log lines kept for the report of a crash.
const LOG_LINES: usize = 80;

/// The last lines of an app's log.
#[derive(Default)]
struct LogTail(VecDeque<String>);

impl LogTail {
  fn push(&mut self, level: &str, tag: &str, message: &str) {
    let letter = level.chars().next().unwrap_or('i').to_ascii_uppercase();
    self.0.push_back(format!("{letter} {tag}: {message}"));
    if self.0.len() > LOG_LINES {
      self.0.pop_front();
    }
  }

  fn text(self) -> String {
    Vec::from(self.0).join("\n")
  }
}

/// Why an app ended by itself, when that is worth a word.
fn failure_of(ended: Ended, log: LogTail) -> Option<Failure> {
  match ended {
    Ended::Stopped | Ended::Finished { code: 0 } => None,
    Ended::Finished { code } => Some(
      Failure::new(
        FailureKind::Crashed,
        format!("The app ended by itself with the code {code}."),
      )
      .detail(log.text()),
    ),
    Ended::Crashed { trace } => Some(
      Failure::new(FailureKind::Crashed, "The app stopped with an error.").detail(format!(
        "{}\n\n{}",
        trace.trim(),
        log.text()
      )),
    ),
  }
}

fn runs_with(found: &Found) -> RunsWith {
  RunsWith {
    options: found.entry.options.clone(),
    build: found.package.build(),
  }
}

impl Engine {
  /// Start an app, or bring its window to the front. It answers when the app
  /// is on the screen.
  pub async fn open(self: &Arc<Self>, id: &str) -> Result<(), Failure> {
    loop {
      let found = self.library.find(id)?;
      match self.live.open(id, runs_with(&found)) {
        Opening::Under => return Ok(()),
        Opening::Front(session) => {
          let driver = self.running_driver().ok_or_else(calls::gone)?;
          let token = match self.host() {
            Some(host) => host.activation_token().await,
            None => None,
          };
          if !calls::show_window(&driver, &session, token).await? {
            log::info!("the system did not let the window of an open app come to the front");
          }
          return Ok(());
        }
        Opening::Closing => {
          if !self.live.gone(id, CLOSE_LIMIT).await {
            return Err(Failure::other("The app is still closing. Try again."));
          }
        }
        Opening::Start { attempt, outcome } => {
          // From now on nobody removes the files of the app. A build that was
          // read before can have gone in between.
          let found = self.library.find(id).unwrap_or(found);
          self.live.starts_with(id, attempt, runs_with(&found));
          self.tell(id);
          // The caller can go away. The start goes on.
          tauri::async_runtime::spawn(self.clone().run(found, attempt));
          return outcome.await.unwrap_or_else(|_| Err(calls::gone()));
        }
      }
    }
  }

  /// One start of an app, from here to its end. Boxed, because an app that
  /// runs can open another one.
  fn run(self: Arc<Self>, found: Found, attempt: u64) -> BoxFuture<'static, ()> {
    Box::pin(self.run_to_the_end(found, attempt))
  }

  async fn run_to_the_end(self: Arc<Self>, found: Found, attempt: u64) {
    if let Target::Device { device_id } = &found.entry.options.target {
      let result = self.run_on_device(&found, device_id.clone()).await;
      if result.is_ok() {
        let build = found.package.build();
        self.library.is_opened(&found.entry.id, Some(build));
      }
      self.end(&found, attempt, result.err());
      return;
    }
    let (driver, session) = match self.start(&found, attempt).await {
      Ok(started) => started,
      Err(failure) => {
        self.end(&found, attempt, Some(failure));
        return;
      }
    };
    let events = driver.events(&session);
    let id = found.entry.id.clone();
    if self.live.has_session(&id, attempt, &session) {
      let engine = self.clone();
      tauri::async_runtime::spawn(async move {
        tokio::time::sleep(SHOWN_AFTER).await;
        engine.shown(&id, attempt);
      });
    } else {
      // A person closed it before it was there.
      let (driver, session) = (driver.clone(), session.clone());
      tauri::async_runtime::spawn(async move {
        if let Err(failure) = calls::stop(&driver, &session).await {
          log::warn!("could not stop an app that nobody waits for: {failure}");
        }
      });
    }
    let failure = self
      .follow(&found, attempt, &driver, &session, events)
      .await;
    self.end(&found, attempt, failure);
  }

  async fn run_on_device(&self, found: &Found, device_id: String) -> Result<(), Failure> {
    let package = &found.package;
    let files = self
      .folders
      .files(&package.package, package.build(), &package.files)?;
    let host = self
      .host()
      .ok_or_else(|| Failure::other("There are no emulators here."))?;
    let installed_at = host
      .open_on_device(OnDevice {
        package: package.package.clone(),
        files,
        installed_at: package.on_devices.get(&device_id).cloned(),
        device_id: device_id.clone(),
      })
      .await?;
    if let Some(at) = installed_at {
      self
        .library
        .is_on_device(&package.package, package.build(), &device_id, at);
    }
    Ok(())
  }

  async fn start(&self, found: &Found, attempt: u64) -> Result<(Arc<Driver>, String), Failure> {
    let Found { package, entry } = found;
    let options = &entry.options;
    let mut files = self
      .folders
      .files(&package.package, package.build(), &package.files)?;
    check_folder(options.folder.as_deref())?;
    let driver = self.driver().await?;
    let adb_port = options
      .adb
      .then(|| self.library.adb_port(&entry.id))
      .transpose()?;
    let proxy = route::connect(&route::gateway(&entry.id, attempt), &options.network).await?;
    let start = Start {
      apk: files.remove(0),
      splits: files,
      profile: entry.id.clone(),
      window: true,
      title: found.name().to_string(),
      host_notifications: options.notifications,
      sound: options.sound,
      microphone: options.microphone,
      offline: options.network == Network::Off,
      proxy,
      shared_folder: options.folder.clone(),
      adb_port,
      ..Start::default()
    }
    .theme(options.theme);
    let deadline = Instant::now() + DATA_LIMIT;
    loop {
      match calls::start(&driver, &start).await {
        Ok(session) => return Ok((driver, session)),
        // The session before this one is on its way out. A person who opens
        // an app right after closing it must not read about that.
        Err(failure) if calls::is_data_in_use(&failure) => {
          let is_wanted = self.live.state(&entry.id) == AppState::Starting;
          if !is_wanted || Instant::now() > deadline {
            return Err(
              Failure::other("The app is still closing. Try again in a moment.")
                .detail(failure.message),
            );
          }
          tokio::time::sleep(DATA_AGAIN).await;
        }
        Err(failure) => return Err(failure),
      }
    }
  }

  /// The app is on the screen.
  fn shown(self: &Arc<Self>, id: &str, attempt: u64) {
    let Some(told) = self.live.shown(id, attempt) else {
      return;
    };
    let build = self.live.runs_with(id).map(|with| with.build);
    self.library.is_opened(id, build);
    self.tell(id);
    let _ = told.send(Ok(()));
  }

  /// Read the events of a session until it ends. Answers what went wrong.
  async fn follow(
    self: &Arc<Self>,
    found: &Found,
    attempt: u64,
    driver: &Arc<Driver>,
    session: &str,
    mut events: Events,
  ) -> Option<Failure> {
    let mut log = LogTail::default();
    while let Some(event) = events.recv().await {
      let event = match serde_json::from_value::<Event>(event) {
        Ok(event) => event,
        Err(error) => {
          log::warn!("an event of an app cannot be read: {error}");
          continue;
        }
      };
      match event {
        Event::FirstFrame => {
          self.shown(&found.entry.id, attempt);
          self.draw_icon(found, driver, session);
        }
        Event::Log {
          level,
          tag,
          message,
        } => log.push(&level, &tag, &message),
        Event::OpenApp { path } => {
          let engine = self.clone();
          tauri::async_runtime::spawn(async move { engine.open_dropped(path).await });
        }
        Event::InstallApp { number, files } => {
          let (engine, driver) = (self.clone(), driver.clone());
          let session = session.to_string();
          tauri::async_runtime::spawn(async move {
            engine.install(&driver, &session, number, files).await;
          });
        }
        Event::Needs { what, message } if what == BROWSER => {
          let (engine, found) = (self.clone(), found.clone());
          tauri::async_runtime::spawn(engine.bring_browser(found, message));
        }
        Event::Needs { what, message } => {
          log::info!("{} needs {what}: {message}", found.package.package);
        }
        Event::Ended(ended) => return failure_of(ended, log),
        Event::Other => {}
      }
    }
    Some(calls::gone().detail(driver.last_words()))
  }

  /// A person dropped an app on the window of another one. Nobody waits for
  /// the answer, so a failure goes to the main window.
  async fn open_dropped(self: &Arc<Self>, path: PathBuf) {
    let file = apk::file_name(&path);
    let (app_id, name, failure) = match self.take_in(vec![path], true).await {
      Err(failure) => (None, file, failure),
      Ok(added) => {
        self.until_set_up(&added.app.id).await;
        match self.open(&added.app.id).await {
          Err(failure) => (Some(added.app.id), added.app.name, failure),
          Ok(()) => return,
        }
      }
    };
    log::warn!("could not open an app that was dropped on a window: {failure}");
    if let Some(host) = self.host() {
      host.tell(Change::Problem(Problem {
        app_id,
        name,
        failure,
      }));
    }
  }

  /// An app installs another one, and a person has agreed.
  async fn install(
    self: &Arc<Self>,
    driver: &Driver,
    session: &str,
    number: u32,
    files: Vec<PathBuf>,
  ) {
    let added = self.take_in(files.clone(), true).await;
    let error = added.err().map(|failure| failure.message);
    if let Err(failure) = calls::answer_install(driver, session, number, error.as_deref()).await {
      log::warn!("could not answer an app that installs another one: {failure}");
    }
    let folders = self.folders.clone();
    if let Err(failure) = blocking(move || folders.discard_handover(&files)).await {
      log::warn!("could not remove the copies of an app: {failure}");
    }
  }

  /// Ask a running app for its picture, when the file alone had none.
  fn draw_icon(self: &Arc<Self>, found: &Found, driver: &Arc<Driver>, session: &str) {
    let (package, build) = (found.package.package.clone(), found.package.build());
    if self.has_icon(&package, build) {
      return;
    }
    let (engine, driver, session) = (self.clone(), driver.clone(), session.to_string());
    tauri::async_runtime::spawn(async move {
      match calls::icon(&driver, &session).await {
        Ok(png) => engine.set_icon(&package, build, &png),
        Err(failure) => log::warn!("{package} has no picture: {failure}"),
      }
    });
  }

  /// The app is gone, or never came. Keeps `failure` unless a person closed
  /// the app or EmuFleet quits.
  fn end(self: &Arc<Self>, found: &Found, attempt: u64, failure: Option<Failure>) {
    let id = &found.entry.id;
    route::disconnect(&route::gateway(id, attempt));
    let Some(end) = self.live.ended(id, attempt) else {
      return;
    };
    let is_own_fault = !matches!(end, End::Closed) && !self.is_quitting();
    if let Some(failure) = failure.clone().filter(|_| is_own_fault) {
      if failure.kind == FailureKind::SetupNeeded {
        self.setup.forget_platform();
      }
      log::warn!("{} has ended: {failure}", found.package.package);
      self.library.note(id, |entry| entry.failure = Some(failure));
    }
    self.live.over(id, attempt);
    self.tell(id);
    if let End::AtStart(told) = end {
      let _ = told.send(failure.map_or(Ok(()), Err));
    }
    if self.is_quitting() {
      return;
    }
    // Its data has another size now, and an old build is free to go.
    let (engine, found) = (self.clone(), found.clone());
    tauri::async_runtime::spawn(async move {
      let Ok(found) = engine.library.find(&found.entry.id) else {
        return;
      };
      let (measurer, package) = (engine.clone(), found.package.package.clone());
      let id = found.entry.id.clone();
      if blocking(move || measurer.measure(&found)).await.is_ok() {
        engine.tell(&id);
      }
      let adding = engine.adding.lock().await;
      engine.discard_old_builds(&package, &adding).await;
      drop(adding);
      engine.prepare_once(&package).await;
    });
  }

  /// Close an app. It has 3 seconds to save, and this waits until it is gone.
  /// An app that BareAPK is still starting stays "closing" until that start
  /// has an answer: only then nobody uses its data any more.
  pub async fn close(self: &Arc<Self>, id: &str) -> Result<(), Failure> {
    let found = self.library.find(id)?;
    let Closing::Stop { attempt, session } = self.live.close(id) else {
      return Ok(());
    };
    self.tell(id);
    let is_elsewhere = matches!(found.entry.options.target, Target::Device { .. });
    match (session, self.running_driver()) {
      (Some(session), Some(driver)) => {
        match calls::stop(&driver, &session).await {
          Err(failure) if failure.kind != FailureKind::NotFound => return Err(failure),
          // It is gone, and its last event is on the way.
          _ => _ = self.live.gone(id, LAST_EVENT).await,
        }
        self.end(&found, attempt, None);
        self.live.gone(id, LAST_EVENT).await;
      }
      // The emulator goes on, and nobody waits for the app on it.
      (None, _) if is_elsewhere => self.end(&found, attempt, None),
      _ => _ = self.live.gone(id, CLOSE_LIMIT).await,
    }
    Ok(())
  }

  /// Save the options. What a running app can change at once, it changes.
  pub async fn set_options(self: &Arc<Self>, id: &str, options: Options) -> Result<App, Failure> {
    let before = self.library.find(id)?.entry.options;
    if options.folder != before.folder {
      check_folder(options.folder.as_deref())?;
    }
    if options.network != before.network {
      route::check(&options.network)?;
    }
    let (entry, chosen) = (id.to_string(), options.clone());
    self
      .save(move |library| library.set_options(&entry, &chosen))
      .await?;
    self.change_running(id, &before, &options).await;
    self.tell(id);
    self.app(id)
  }

  async fn change_running(&self, id: &str, before: &Options, options: &Options) {
    let (Some((attempt, session)), Some(driver)) = (self.live.session(id), self.running_driver())
    else {
      return;
    };
    if options.theme != before.theme && options.theme != Theme::System {
      match calls::set_theme(&driver, &session, options.theme == Theme::Dark).await {
        Ok(()) => self.live.applied(id, |now| now.theme = options.theme),
        Err(failure) => log::warn!("the theme waits for the next start: {failure}"),
      }
    }
    if options.network != before.network {
      match self
        .change_network(id, attempt, &driver, &session, &options.network)
        .await
      {
        Ok(()) => self
          .live
          .applied(id, |now| now.network = options.network.clone()),
        Err(failure) => log::warn!("the network waits for the next start: {failure}"),
      }
    }
  }

  /// Give a running app another network. When BareAPK has answered, nothing of
  /// the app goes the old way any more, its web pages included.
  async fn change_network(
    &self,
    id: &str,
    attempt: u64,
    driver: &Driver,
    session: &str,
    network: &Network,
  ) -> Result<(), Failure> {
    let gateway = route::gateway(id, attempt);
    let proxy = route::connect(&gateway, network).await?;
    let is_online = *network != Network::Off;
    calls::set_network(driver, session, is_online, proxy.as_deref()).await?;
    if proxy.is_none() {
      route::disconnect(&gateway);
    }
    Ok(())
  }

  /// Do an action of BareAPK on a running app. A picture comes as Base64.
  pub async fn act(&self, id: &str, action: &str, arguments: Value) -> Result<Value, Failure> {
    let (driver, session) = self.running(id)?;
    calls::act(&driver, &session, action, arguments).await
  }

  fn running(&self, id: &str) -> Result<(Arc<Driver>, String), Failure> {
    self.library.find(id)?;
    match (self.running_driver(), self.live.session(id)) {
      (Some(driver), Some((_, session))) => Ok((driver, session)),
      _ => Err(Failure::other("The app is not open. Open it first.")),
    }
  }

  /// A picture of a running app, as a PNG.
  pub async fn picture(&self, id: &str) -> Result<Vec<u8>, Failure> {
    let (driver, session) = self.running(id)?;
    calls::screenshot(&driver, &session).await
  }

  /// Save a picture of a running app beside the other captures.
  pub async fn screenshot(&self, id: &str) -> Result<PathBuf, Failure> {
    let png = self.picture(id).await?;
    self
      .save_picture(id, png, capture::default_screenshot_dir())
      .await
  }

  /// Save a picture in a folder. It never replaces a file.
  pub async fn save_picture(
    &self,
    id: &str,
    png: Vec<u8>,
    folder: PathBuf,
  ) -> Result<PathBuf, Failure> {
    let found = self.library.find(id)?;
    let (id, name) = (id.to_string(), found.name().to_string());
    blocking(move || write_picture(&folder, &id, &name, &png)).await?
  }
}

fn write_picture(folder: &Path, id: &str, name: &str, png: &[u8]) -> Result<PathBuf, Failure> {
  let failed = |path: &Path, error| Failure::io("save the picture", path, &error);
  std::fs::create_dir_all(folder).map_err(|error| failed(folder, error))?;
  let stamp = capture::now_label();
  let file = capture::file_name(&NamePlan {
    device: name,
    stamp: &stamp,
    suffix: None,
    extension: "png",
  });
  let stem = file.trim_end_matches(".png");
  let path = capture::unique_path_on_disk(folder, stem, "png");
  std::fs::write(&path, png).map_err(|error| failed(&path, error))?;
  let size = capture::screenshot::png_size(png);
  history::remember(CaptureEntry::Screenshot {
    device_id: id.to_string(),
    device_label: name.to_string(),
    captured_at: stamp,
    path: path.to_string_lossy().into_owned(),
    bytes: png.len() as u64,
    width: size.map(|(width, _)| width),
    height: size.map(|(_, height)| height),
  });
  Ok(path)
}

fn check_folder(folder: Option<&str>) -> Result<(), Failure> {
  let Some(folder) = folder else {
    return Ok(());
  };
  let path = Path::new(folder);
  if !path.is_dir() {
    return Err(
      Failure::new(
        FailureKind::FolderMissing,
        "The folder of this app is not there. Choose another one.",
      )
      .detail(folder),
    );
  }
  crate::folder::check(path)
    .map(drop)
    .map_err(|refusal| Failure::other(refusal).detail(folder))
}
