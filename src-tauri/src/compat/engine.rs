//! The engine: the library, the one driver, and what the interface sees.

use super::adb;
use super::apk;
use super::calls;
use super::driver::Driver;
use super::files::{Build, Folders, Leftover, new_entry_id};
use super::host::{Change, Host};
use super::library::{Entry, Found, Library, Package};
use super::live::Table;
use super::model::{App, AppState, Failure, Options, Plan};
use super::phone;
use super::picture::png_data_url;
use super::prepare::Preparer;
use super::program::{self, Programs};
use super::setup::Job;
use crate::phones::Phones;
use crate::phones::movement::Walks;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::Duration;

/// Apps get 3 seconds to save, all at once, and then the driver has to go.
const QUIT_LIMIT: Duration = Duration::from_secs(6);
const WRITE_LIMIT: Duration = Duration::from_secs(2);

pub struct Engine {
  pub(super) folders: Folders,
  pub(super) library: Arc<Library>,
  pub(super) phones: Arc<Phones>,
  /// The phones that move.
  pub(super) walks: Walks,
  /// Held while an open app gets what is new on its phone.
  pub(super) bringing: tokio::sync::Mutex<()>,
  pub(super) programs: Programs,
  pub(super) live: Table,
  pub(super) setup: Job,
  pub(super) preparer: Preparer,
  /// Held while an app is added, so a file dropped twice is one app.
  pub(super) adding: tokio::sync::Mutex<()>,
  driver: Mutex<Option<Arc<Driver>>>,
  starting: tokio::sync::Mutex<()>,
  /// The picture of each build of an app, as a `data:` URL.
  icons: Mutex<HashMap<(String, Build), Option<String>>>,
  /// Bytes on the disk, by entry.
  sizes: Mutex<HashMap<String, u64>>,
  host: OnceLock<Arc<dyn Host>>,
  quitting: AtomicBool,
  /// The person knows that the list of apps was lost.
  knows_of_loss: AtomicBool,
}

/// Where this process has the apps and the program that runs them.
fn places() -> (Folders, Programs) {
  let folders = Folders::new(crate::paths::data_root().join("compat"));
  let programs = Programs::Managed(folders.root().join("program"));
  (folders, programs)
}

/// The engine of this process, below the data root.
pub fn engine() -> &'static Arc<Engine> {
  static ENGINE: OnceLock<Arc<Engine>> = OnceLock::new();
  ENGINE.get_or_init(|| {
    let (folders, programs) = places();
    Engine::new(folders, programs)
  })
}

/// Apps can start, as far as the disk says it. For the command line, which
/// must not start an engine beside that of the app.
pub fn has_files() -> bool {
  let (folders, programs) = places();
  folders.has_android_files() && programs.find().is_some()
}

pub(super) fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
  mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Run work that waits for the disk, away from the async threads.
pub(super) async fn blocking<R: Send + 'static>(
  work: impl FnOnce() -> R + Send + 'static,
) -> Result<R, Failure> {
  tauri::async_runtime::spawn_blocking(work)
    .await
    .map_err(|error| Failure::other("EmuFleet stopped this work.").detail(error.to_string()))
}

impl Engine {
  pub fn new(folders: Folders, programs: Programs) -> Arc<Self> {
    let library = Library::open(folders.root());
    if library.is_lost() {
      adopt(&library, &folders);
    }
    let phones = Phones::open(folders.root());
    phone::settle(&library, &phones);
    Arc::new(Self {
      library,
      phones: Arc::new(phones),
      walks: Walks::default(),
      bringing: tokio::sync::Mutex::default(),
      folders,
      programs,
      live: Table::default(),
      setup: Job::default(),
      preparer: Preparer::default(),
      adding: tokio::sync::Mutex::default(),
      driver: Mutex::default(),
      starting: tokio::sync::Mutex::default(),
      icons: Mutex::default(),
      sizes: Mutex::default(),
      host: OnceLock::new(),
      quitting: AtomicBool::new(false),
      knows_of_loss: AtomicBool::new(false),
    })
  }

  /// Send changes to `host` from now on, and finish what a crash cut off.
  pub fn bind(self: &Arc<Self>, host: Arc<dyn Host>) {
    if self.host.set(host).is_err() {
      return;
    }
    // A person has asked for it before the last quit.
    if self.library.wish().is_some() && program::obstacle().is_none() {
      self.go_on(None);
    }
    let engine = self.clone();
    tauri::async_runtime::spawn(async move {
      let folders = engine.folders.clone();
      if let Err(failure) = blocking(move || folders.sweep()).await {
        log::warn!("the cleanup of the apps has stopped: {failure}");
      }
      engine.finish_removals().await;
      engine.update_program().await;
      engine.renew_files().await;
      // The work does both at its end.
      if engine.library.wish().is_none() {
        engine.fill_in().await;
        engine.prepare_all().await;
      }
    });
  }

  pub(super) fn host(&self) -> Option<&Arc<dyn Host>> {
    self.host.get()
  }

  // -------------------------------------------------------------------------
  // What the interface sees
  // -------------------------------------------------------------------------

  pub(super) fn view(&self, found: &Found) -> App {
    let Found { package, entry } = found;
    let state = self.live.state(&entry.id);
    let runs_with = self.live.runs_with(&entry.id);
    App {
      id: entry.id.clone(),
      phone_id: entry.phone.clone(),
      name: found.name().to_string(),
      package: package.package.clone(),
      version: package.version.clone(),
      version_code: package.version_code,
      icon: self.icon(&package.package, package.build()),
      added_at: entry.added_at,
      last_opened_at: entry.last_opened_at,
      needs_restart: state == AppState::Running
        && runs_with.is_some_and(|with| {
          with.options != entry.options
            || with.build != package.build()
            || self.is_behind(entry, &with)
        }),
      state,
      setting_up: self.is_setting_up(found),
      options: entry.options.clone(),
      adb_address: entry
        .adb_port
        .filter(|_| entry.options.adb)
        .map(adb::address),
      size_bytes: lock(&self.sizes).get(&entry.id).copied(),
      failure: entry.failure.clone(),
    }
  }

  fn icon(&self, package: &str, build: Build) -> Option<String> {
    lock(&self.icons)
      .entry((package.to_string(), build))
      .or_insert_with(|| {
        self
          .folders
          .icon(package, build)
          .map(|png| png_data_url(&png))
      })
      .clone()
  }

  /// Keep a picture for a build of an app and show it.
  pub(super) fn set_icon(&self, package: &str, build: Build, png: &[u8]) {
    if let Err(error) = self.folders.save_icon(package, build, png) {
      log::warn!("could not save the picture of {package}: {error}");
      return;
    }
    self.forget_icon(package);
    self.tell_all(package);
  }

  pub(super) fn has_icon(&self, package: &str, build: Build) -> bool {
    self.icon(package, build).is_some()
  }

  pub(super) fn forget_icon(&self, package: &str) {
    lock(&self.icons).retain(|(known, _), _| known != package);
  }

  /// Tell the windows about one entry. One word at a time, so the last one
  /// that they hear is the newest.
  pub(super) fn tell(&self, id: &str) {
    let mut told = lock(&self.setup.told);
    let Ok(app) = self.app(id) else {
      told.remove(id);
      return;
    };
    if app.setting_up {
      told.insert(id.to_string());
    } else {
      told.remove(id);
    }
    if let Some(host) = self.host() {
      host.tell(Change::App(Box::new(app)));
    }
  }

  /// Tell the windows about every entry of a package.
  pub(super) fn tell_all(&self, package: &str) {
    for entry in self
      .library
      .package(package)
      .into_iter()
      .flat_map(|package| package.copies)
    {
      self.tell(&entry.id);
    }
  }

  /// Every entry, the oldest first. When the list was lost, the first call
  /// says so.
  pub async fn apps(self: &Arc<Self>) -> Result<Vec<App>, Failure> {
    if self.library.is_lost() && !self.knows_of_loss.swap(true, Ordering::SeqCst) {
      let detail = self.library.warning().unwrap_or_default();
      return Err(
        Failure::other(
          "The list of apps was damaged. EmuFleet has made a new one from the apps on the disk. \
           Their data is still there. Names and settings that you gave them are gone.",
        )
        .detail(detail),
      );
    }
    let unknown: Vec<Found> = {
      let sizes = lock(&self.sizes);
      let all = self.library.list().into_iter();
      all
        .filter(|found| !sizes.contains_key(&found.entry.id))
        .collect()
    };
    if !unknown.is_empty() {
      let engine = self.clone();
      blocking(move || unknown.iter().for_each(|found| engine.measure(found))).await?;
    }
    let all = self.library.list().into_iter();
    // An entry that is removed meanwhile is not in the list any more.
    Ok(
      all
        .filter_map(|found| self.app(&found.entry.id).ok())
        .collect(),
    )
  }

  /// One entry. An app can end while this reads, and then the state and the
  /// reason must be those of the same moment.
  pub fn app(&self, id: &str) -> Result<App, Failure> {
    loop {
      let before = self.live.state(id);
      let app = self.view(&self.library.find(id)?);
      if app.state == before {
        return Ok(app);
      }
    }
  }

  /// Read how much an entry has on the disk. It waits for the disk.
  pub(super) fn measure(&self, found: &Found) {
    let Found { package, entry } = found;
    let size = self
      .folders
      .size(&package.package, package.build(), &entry.id);
    lock(&self.sizes).insert(entry.id.clone(), size);
  }

  pub(super) fn forget_size(&self, id: &str) {
    lock(&self.sizes).remove(id);
  }

  /// Sort the files of one drop into apps.
  pub async fn plan(&self, paths: Vec<String>) -> Result<Plan, Failure> {
    blocking(move || apk::plan(paths)).await
  }

  /// Change the library and wait for the disk, away from the async threads:
  /// a disk that hangs must hold up nothing else.
  pub(super) async fn save<R: Send + 'static>(
    &self,
    change: impl FnOnce(&Library) -> Result<R, Failure> + Send + 'static,
  ) -> Result<R, Failure> {
    let library = self.library.clone();
    blocking(move || change(&library)).await?
  }

  pub async fn rename(&self, id: &str, name: &str) -> Result<App, Failure> {
    let (entry, name) = (id.to_string(), name.to_string());
    let found = self
      .save(move |library| library.rename(&entry, &name))
      .await?;
    self.tell(id);
    Ok(self.view(&found))
  }

  // -------------------------------------------------------------------------
  // The driver
  // -------------------------------------------------------------------------

  /// The driver, when it runs.
  pub(super) fn running_driver(&self) -> Option<Arc<Driver>> {
    let driver = lock(&self.driver).clone();
    driver.filter(|driver| driver.is_alive())
  }

  /// The driver, started when it does not run.
  pub(super) async fn driver(&self) -> Result<Arc<Driver>, Failure> {
    let _one_start = self.starting.lock().await;
    if let Some(driver) = self.running_driver() {
      return Ok(driver);
    }
    if self.is_quitting() {
      return Err(Failure::cancelled("EmuFleet is closing."));
    }
    if let Some(obstacle) = program::obstacle() {
      return Err(obstacle);
    }
    let program = self.programs.find().ok_or_else(calls::setup_needed)?;
    let root = self.folders.root().to_path_buf();
    let path = program.path.clone();
    let driver = blocking(move || {
      std::fs::create_dir_all(&root)?;
      Driver::start(&program.path, &root, &program.arguments)
    })
    .await?
    .map_err(|error| {
      Failure::other("The program that runs the apps cannot start.")
        .detail(format!("{}: {error}", path.display()))
    })?;
    // Its first answer proves that it works.
    let version = calls::version(&driver).await?;
    log::info!("bareapk {version} runs the apps");
    *lock(&self.driver) = Some(driver.clone());
    // The quit came while it started, and did not see it.
    if self.is_quitting() {
      driver.finish(Duration::ZERO);
      return Err(Failure::cancelled("EmuFleet is closing."));
    }
    Ok(driver)
  }

  /// Let the next request start the program again, unless an app needs it.
  pub(super) async fn renew_driver(&self) {
    let _no_start = self.starting.lock().await;
    if self.live.count() > 0 {
      return;
    }
    let Some(driver) = lock(&self.driver).take() else {
      return;
    };
    if let Err(failure) = blocking(move || driver.finish(QUIT_LIMIT)).await {
      log::warn!("could not end the old program: {failure}");
    }
    // The new one can need more files than the old one.
    self.setup.forget_platform();
  }

  // -------------------------------------------------------------------------
  // Quit
  // -------------------------------------------------------------------------

  pub(super) fn is_quitting(&self) -> bool {
    self.quitting.load(Ordering::SeqCst)
  }

  /// Apps that are open now.
  pub fn open_count(&self) -> usize {
    self.live.count()
  }

  /// End every app and the driver. Each app has 3 seconds to save, all at
  /// the same time. It waits, and a second call does nothing.
  pub fn shut_down(&self) {
    self.quitting.store(true, Ordering::SeqCst);
    self.preparer.stop();
    self.end_walks();
    let Some(driver) = lock(&self.driver).take() else {
      self.write_last();
      return;
    };
    let open = self.open_count();
    if driver.finish(QUIT_LIMIT) {
      log::info!("ended {open} Android app(s) and their program");
    } else {
      log::warn!("the program of {open} Android app(s) did not end in time and was stopped");
    }
    self.write_last();
  }

  /// Write the last changes. A stalled disk can take minutes, and the quit
  /// does not wait for that: a write that is cut off leaves the list of
  /// before.
  fn write_last(&self) {
    let library = self.library.clone();
    let (done, is_done) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
      library.flush();
      let _ = done.send(());
    });
    if is_done.recv_timeout(WRITE_LIMIT).is_err() {
      log::warn!("the disk is too slow for the last changes of the list of apps");
    }
  }

  /// The quit did not happen: apps can open again.
  pub fn stay(self: &Arc<Self>) {
    self.quitting.store(false, Ordering::SeqCst);
    if self.library.wish().is_some() {
      self.go_on(None);
    }
  }

  #[cfg(test)]
  pub fn kill_driver(&self) {
    if let Some(driver) = self.running_driver() {
      driver.kill();
    }
  }
}

/// Make a list again from what is on the disk.
fn adopt(library: &Library, folders: &Folders) {
  for app in folders.leftovers() {
    let package = match read_leftover(folders, &app) {
      Ok(package) => package,
      Err(failure) => {
        log::warn!("an app on the disk cannot be read: {failure}");
        continue;
      }
    };
    let name = package.package.clone();
    if let Err(failure) = library.put(package, false) {
      log::warn!("{name} did not come back into the list: {failure}");
    }
  }
}

fn read_leftover(folders: &Folders, app: &Leftover) -> Result<Package, Failure> {
  let files = folders.files(&app.package, app.build, &app.files)?;
  let facts = apk::read(&files)?;
  if facts.package != app.package {
    return Err(Failure::other(format!(
      "the folder of {} has {}",
      app.package, facts.package
    )));
  }
  let mut ids = app.ids.clone();
  if ids.is_empty() {
    ids.push(new_entry_id());
  }
  let copies = ids.into_iter().enumerate().map(|(index, id)| Entry {
    name: (index > 0).then(|| format!("{} {}", facts.label, index + 1)),
    ..Entry::new(id, "", Options::default())
  });
  Ok(Package {
    copies: copies.collect(),
    package: facts.package,
    label: facts.label,
    version: facts.version,
    version_code: app.build.version_code,
    build_number: app.build.number,
    files: app.files.clone(),
    signers: None,
    prepared: false,
    abis: None,
    // Nobody knows any more who has added it.
    waits_for_open: true,
    needs_browser: false,
  })
}
