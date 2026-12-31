//! Starts and ends the workers, and keeps what they last said.

use super::link::Link;
use super::record::{self, Record};
use super::state::{Answer, DeviceFolder, EVENT, Status};
use super::watch::Signal;
use super::worker::Worker;
use super::{guest, host};
use crate::adb::serial::Serial;
use crate::device::{Device, DeviceStatus, DeviceStore};
use crate::devsettings::SettingsStore;
use std::collections::HashMap;
use std::path::Path;
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Mutex, MutexGuard, OnceLock};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, Manager};

/// How long a quit waits for copies to end cleanly.
const QUIT: Duration = Duration::from_secs(2);
/// How long an emulator that saves its state waits for a worker.
const REST: Duration = Duration::from_secs(5);
/// How long adb and Android take to see that a connection is closed.
const CLOSING: Duration = Duration::from_millis(300);

struct Running {
  link: Link,
  signals: Sender<Signal>,
  thread: Option<JoinHandle<()>>,
}

#[derive(Default)]
struct Shared {
  workers: HashMap<String, Running>,
  shown: HashMap<String, Status>,
  app: Option<AppHandle>,
}

fn shared() -> MutexGuard<'static, Shared> {
  static SHARED: OnceLock<Mutex<Shared>> = OnceLock::new();
  SHARED
    .get_or_init(Mutex::default)
    .lock()
    .unwrap_or_else(|e| e.into_inner())
}

fn folder_of(app: &AppHandle, device_id: &str) -> Option<String> {
  app
    .try_state::<SettingsStore>()
    .and_then(|settings| settings.get(device_id).folder)
}

/// Start the worker of an emulator that has just booted, if it has a folder.
pub fn device_ready(app: &AppHandle, device: &Device) {
  if folder_of(app, &device.id).is_none() || device.status != DeviceStatus::Running {
    return;
  }
  let serial = match Serial::for_device(device) {
    Ok(serial) => serial,
    Err(e) => {
      log::warn!("the folder of {} has no emulator: {e}", device.id);
      return;
    }
  };
  let link = Link::new(app.clone(), device);
  let (signals, heard) = mpsc::channel();
  let mut shared = shared();
  shared.app = Some(app.clone());
  let before = shared.workers.remove(&device.id).and_then(|running| {
    running.link.stop();
    // It is gone when nobody listens.
    let _ = running.signals.send(Signal::Wake);
    running.thread
  });
  let worker = Worker::new(link.clone(), serial, heard, signals.clone());
  let thread = std::thread::Builder::new()
    .name("folder".into())
    .spawn(move || {
      // Two workers must never copy to the same emulator.
      if let Some(before) = before
        && before.join().is_err()
      {
        log::error!("a folder worker ended with a panic");
      }
      worker.run();
    });
  match thread {
    Ok(thread) => {
      shared.workers.insert(
        device.id.clone(),
        Running {
          link,
          signals,
          thread: Some(thread),
        },
      );
    }
    Err(e) => log::error!("the folder of {} could not start: {e}", device.id),
  }
}

/// Start the workers of emulators that already run when EmuFleet starts.
pub fn resume(app: &AppHandle) {
  if let Some(devices) = app.try_state::<DeviceStore>() {
    for device in devices.list() {
      device_ready(app, &device);
    }
  }
}

/// The worker has nothing more to do. False when that changed just now.
pub fn leave(link: &Link, signals: &Receiver<Signal>) -> bool {
  let mut shared = shared();
  if link.runs() && link.path().is_some() {
    while signals.try_recv().is_ok() {}
    return false;
  }
  if shared
    .workers
    .get(link.device_id())
    .is_some_and(|running| running.link.is_same(link))
  {
    shared.workers.remove(link.device_id());
    drop(shared);
    show(link.device_id(), Status::Idle);
  }
  true
}

/// Keep what a worker says, and tell the windows when it is new.
pub fn show(device_id: &str, status: Status) {
  let mut shared = shared();
  if shared.shown.get(device_id).unwrap_or(&Status::Idle) == &status {
    return;
  }
  shared.shown.insert(device_id.to_string(), status);
  let app = shared.app.clone();
  drop(shared);
  if let Some(app) = app {
    tell(&app, device_id);
  }
}

pub fn status(device_id: &str) -> Status {
  shared().shown.get(device_id).cloned().unwrap_or_default()
}

fn tell(app: &AppHandle, device_id: &str) {
  if let Err(e) = app.emit(EVENT, get(app, device_id)) {
    log::warn!("could not emit {EVENT}: {e}");
  }
}

pub fn get(app: &AppHandle, device_id: &str) -> DeviceFolder {
  DeviceFolder {
    device_id: device_id.to_string(),
    path: folder_of(app, device_id),
    android_path: guest::ROOT,
    status: status(device_id),
  }
}

/// Give an emulator a folder, or take it away. Nothing is deleted on either
/// side when it goes.
pub async fn set(
  app: &AppHandle,
  device_id: &str,
  path: Option<String>,
) -> Result<DeviceFolder, String> {
  let devices = app.state::<DeviceStore>();
  if devices.get(device_id).is_none() {
    return Err("Device not found".to_string());
  }
  let path = match path {
    Some(path) => Some(
      tokio::task::spawn_blocking(move || check(Path::new(&path)))
        .await
        .map_err(|e| e.to_string())??,
    ),
    None => None,
  };
  if folder_of(app, device_id) != path {
    app
      .state::<SettingsStore>()
      .update(device_id, |settings| settings.folder = path)?;
    changed(app, device_id);
  }
  Ok(get(app, device_id))
}

/// The setting of an emulator is another one now.
pub fn changed(app: &AppHandle, device_id: &str) {
  let working = {
    let mut shared = shared();
    shared.app = Some(app.clone());
    shared.shown.remove(device_id);
    shared.workers.get(device_id).is_some_and(|running| {
      running.link.change();
      running.link.runs() && running.signals.send(Signal::Wake).is_ok()
    })
  };
  if !working {
    if folder_of(app, device_id).is_none() {
      detach(&record::file_of(device_id));
    } else if let Some(device) = app
      .try_state::<DeviceStore>()
      .and_then(|devices| devices.get(device_id))
    {
      device_ready(app, &device);
    }
  }
  tell(app, device_id);
}

/// An answer to what the folder of an emulator asked.
pub fn confirm(app: &AppHandle, device_id: &str, answer: Answer) -> Result<DeviceFolder, String> {
  let heard = shared()
    .workers
    .get(device_id)
    .is_some_and(|running| running.signals.send(Signal::Answer(answer)).is_ok());
  if heard {
    Ok(get(app, device_id))
  } else {
    Err("The emulator is not running, or it has no folder.".to_string())
  }
}

/// The folder is taken away. When it comes back later, a file that is missing
/// on one side by then was not deleted for the other side.
pub fn detach(file: &Path) {
  if let Some(mut record) = Record::load(file) {
    record.distrust();
    // The next folder may be empty from the start.
    record.emptied = false;
    record.empty_on_purpose = false;
    if let Err(e) = record.save(file) {
      log::warn!("{e}");
      record::remove(file);
    }
  }
}

/// The folder of one emulator has no connection while this is held.
pub struct Still(Option<(Link, Sender<Signal>)>);

impl Drop for Still {
  fn drop(&mut self) {
    if let Some((link, signals)) = self.0.take() {
      link.rest.release();
      // It is gone when nobody listens.
      let _ = signals.send(Signal::Wake);
    }
  }
}

/// Close the connections of a folder before the emulator on this console port
/// saves or loads its state.
pub async fn hold_still(port: u16) -> Still {
  let worker = shared()
    .workers
    .values()
    .find(|running| running.link.port() == port)
    .map(|running| (running.link.clone(), running.signals.clone()));
  let Some((link, signals)) = worker else {
    return Still(None);
  };
  link.rest.ask();
  wait_for_rest(&link, &signals).await;
  Still(Some((link, signals)))
}

/// End the folder's work before the emulator on this console port stops.
pub async fn end(port: u16) {
  let worker = shared()
    .workers
    .values()
    .find(|running| running.link.port() == port)
    .map(|running| (running.link.clone(), running.signals.clone()));
  if let Some((link, signals)) = worker {
    link.rest.ask();
    link.stop();
    wait_for_rest(&link, &signals).await;
  }
}

async fn wait_for_rest(link: &Link, signals: &Sender<Signal>) {
  // It is gone when nobody listens, and has answered then.
  let _ = signals.send(Signal::Wake);
  let until = Instant::now() + REST;
  while !link.rest.is_answered() {
    if Instant::now() > until {
      log::warn!(
        "the folder of {} did not close its connections in time",
        link.device_id()
      );
      return;
    }
    tokio::time::sleep(Duration::from_millis(20)).await;
  }
  tokio::time::sleep(CLOSING).await;
}

/// Forget an emulator that is deleted.
pub fn forget(device_id: &str) {
  let mut shared = shared();
  if let Some(running) = shared.workers.remove(device_id) {
    running.link.stop();
  }
  shared.shown.remove(device_id);
  drop(shared);
  record::remove(&record::file_of(device_id));
}

/// End all copies, so that no part of a file stays behind.
pub fn stop_all() {
  let threads: Vec<_> = shared()
    .workers
    .drain()
    .filter_map(|(_, running)| {
      running.link.stop();
      // It is gone when nobody listens.
      let _ = running.signals.send(Signal::Wake);
      running.thread
    })
    .collect();
  let until = Instant::now() + QUIT;
  while threads.iter().any(|thread| !thread.is_finished()) && Instant::now() < until {
    std::thread::sleep(Duration::from_millis(20));
  }
}

/// The folder as it is stored, or why it cannot be one.
fn check(path: &Path) -> Result<String, String> {
  let name = path
    .file_name()
    .map(|name| name.to_string_lossy().into_owned())
    .unwrap_or_default();
  if !path.is_absolute() {
    return Err("The folder needs a full path.".to_string());
  }
  let real = path
    .canonicalize()
    .map_err(|_| format!("{name} is not there."))?;
  if !real.is_dir() {
    return Err(format!("{name} is not a folder."));
  }
  if real.parent().is_none() {
    return Err("A whole disk cannot be the folder. Choose a folder on it.".to_string());
  }
  for own in [crate::paths::config_dir(), crate::paths::cache_dir()] {
    let own = own.canonicalize().unwrap_or(own);
    if own.starts_with(&real) || real.starts_with(&own) {
      return Err(format!(
        "EmuFleet keeps its own files in {name}. Choose another folder."
      ));
    }
  }
  host::identity(&real).map_err(|_| format!("{name} cannot be read."))?;
  path
    .to_str()
    .map(|path| path.trim_end_matches(['/', '\\']).to_string())
    .ok_or_else(|| format!("The path of {name} has letters that EmuFleet cannot store."))
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn only_a_real_folder_can_be_the_folder() {
    let root = tempfile::tempdir().expect("root");
    let file = root.path().join("a.txt");
    std::fs::write(&file, "a").expect("write");
    assert!(check(&file).is_err());
    assert!(check(&root.path().join("missing")).is_err());
    assert!(check(Path::new("relative")).is_err());
    #[cfg(unix)]
    assert!(check(Path::new("/")).is_err());
    let kept = check(&root.path().join("")).expect("folder");
    assert_eq!(kept, root.path().to_string_lossy());
  }

  #[test]
  fn a_folder_that_was_away_deletes_nothing_when_it_comes_back() {
    let dir = tempfile::tempdir().expect("dir");
    let file = dir.path().join("a.json");
    let mut record = Record::new("/x".into(), "42".into());
    record.mark = "m".into();
    record.agreed = true;
    record.save(&file).expect("save");
    detach(&file);
    let after = Record::load(&file).expect("record");
    assert_eq!((after.mark.as_str(), after.identity.as_str()), ("", ""));
    assert!(after.agreed);
  }
}
