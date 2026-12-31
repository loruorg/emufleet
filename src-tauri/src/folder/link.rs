//! What a worker knows of the app: whether its emulator still runs, which
//! folder it has, and whether it should stop.

use crate::device::{Device, DeviceStatus, DeviceStore};
use crate::devsettings::SettingsStore;
use std::io;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use tauri::{AppHandle, Manager};

/// How others ask a worker to close its connections to the emulator, and how
/// it answers. A state that is saved with them holds a copy and a watch that
/// nobody ever ends after it is loaded.
#[derive(Debug, Default)]
pub struct Rest {
  asked: AtomicUsize,
  closed: AtomicBool,
}

impl Rest {
  pub fn ask(&self) {
    // The last answer was to another question, except while one still holds.
    if self.asked.fetch_add(1, Ordering::SeqCst) == 0 {
      self.closed.store(false, Ordering::SeqCst);
    }
  }

  pub fn release(&self) {
    self.asked.fetch_sub(1, Ordering::SeqCst);
  }

  pub fn is_asked(&self) -> bool {
    self.asked.load(Ordering::SeqCst) > 0
  }

  /// All connections are closed, and stay so while somebody asks.
  pub fn answer(&self) {
    self.closed.store(true, Ordering::SeqCst);
  }

  pub fn is_answered(&self) -> bool {
    self.closed.load(Ordering::SeqCst)
  }
}

#[derive(Clone)]
pub struct Link {
  app: AppHandle,
  device_id: String,
  /// The run of the emulator that the worker is for.
  port: u16,
  started: Option<String>,
  stop: Arc<AtomicBool>,
  /// The setting changed since the worker read it.
  changed: Arc<AtomicBool>,
  pub rest: Arc<Rest>,
}

impl Link {
  pub fn new(app: AppHandle, device: &Device) -> Self {
    Self {
      app,
      device_id: device.id.clone(),
      port: device.port,
      started: device.boot_started_at.clone(),
      stop: Arc::default(),
      changed: Arc::default(),
      rest: Arc::default(),
    }
  }

  pub fn port(&self) -> u16 {
    self.port
  }

  pub fn device_id(&self) -> &str {
    &self.device_id
  }

  fn device(&self) -> Option<Device> {
    self.app.try_state::<DeviceStore>()?.get(&self.device_id)
  }

  fn is_run(&self, device: &Device) -> bool {
    device.status == DeviceStatus::Running
      && device.port == self.port
      && device.boot_started_at == self.started
  }

  /// The same run of the emulator is still up, and nobody ended the worker.
  pub fn runs(&self) -> bool {
    !self.stop.load(Ordering::SeqCst) && self.device().is_some_and(|device| self.is_run(&device))
  }

  pub fn is_paused(&self) -> bool {
    self
      .device()
      .is_some_and(|device| crate::vmstate::is_paused(&device))
  }

  /// The folder that the emulator should have now.
  pub fn path(&self) -> Option<String> {
    self
      .app
      .try_state::<SettingsStore>()?
      .get(&self.device_id)
      .folder
  }

  /// Asked between the steps of a copy. An error ends it.
  pub fn go_on(&self) -> io::Result<()> {
    let why = if self.stop.load(Ordering::SeqCst) {
      "stopped"
    } else if self.changed.load(Ordering::SeqCst) {
      "the folder changed"
    } else if self.rest.is_asked() {
      "the emulator saves its state"
    } else if self.is_paused() {
      "the emulator is paused"
    } else {
      return Ok(());
    };
    Err(io::Error::other(why))
  }

  pub fn stop(&self) {
    self.stop.store(true, Ordering::SeqCst);
  }

  pub fn change(&self) {
    self.changed.store(true, Ordering::SeqCst);
  }

  /// The worker reads the setting now.
  pub fn settle(&self) {
    self.changed.store(false, Ordering::SeqCst);
  }

  pub fn is_same(&self, other: &Self) -> bool {
    Arc::ptr_eq(&self.stop, &other.stop)
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn an_old_answer_does_not_count_for_a_new_question() {
    let rest = Rest::default();
    rest.ask();
    assert!(rest.is_asked() && !rest.is_answered());
    rest.answer();
    // A second question while the first one holds finds all closed.
    rest.ask();
    assert!(rest.is_answered());
    rest.release();
    assert!(rest.is_asked());
    rest.release();
    assert!(!rest.is_asked());
    rest.ask();
    assert!(!rest.is_answered());
  }
}
