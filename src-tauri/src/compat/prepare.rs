//! Makes the first start of an app as fast as the next ones.
//!
//! `bareapk prepare` runs an app without a window and a network and keeps
//! what a start needs. It happens in the background, for one app at a time
//! and with a low priority. Nothing waits for it: an app that is opened
//! meanwhile starts at once.

use super::engine::{Engine, blocking, lock};
use super::library::Package;
use super::model::AppState;
use super::program::Program;
use crate::runtime::proc::{kill_and_reap, user_command};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// BareAPK needs a minute for each of three runs at most.
const LIMIT: Duration = Duration::from_secs(200);
const LOOK_EVERY: Duration = Duration::from_millis(200);

#[derive(Debug, Default)]
pub struct Preparer {
  /// Held by the app that has its turn.
  turn: tokio::sync::Mutex<()>,
  running: Mutex<Option<Child>>,
}

impl Preparer {
  /// End the run that is under way, for the quit.
  pub fn stop(&self) {
    if let Some(mut child) = lock(&self.running).take() {
      kill_and_reap(&mut child);
    }
  }
}

fn command(program: &Program, data: &Path, files: &[PathBuf]) -> Command {
  #[cfg(unix)]
  let mut command = {
    let mut command = user_command("nice");
    command.args(["-n", "10"]).arg(&program.path);
    command
  };
  #[cfg(windows)]
  let mut command = {
    use std::os::windows::process::CommandExt;
    const BELOW_NORMAL_PRIORITY_CLASS: u32 = 0x4000;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let mut command = user_command(&program.path);
    command.creation_flags(BELOW_NORMAL_PRIORITY_CLASS | CREATE_NO_WINDOW);
    command
  };
  command
    .args(&program.arguments)
    .arg("--data")
    .arg(data)
    .arg("prepare")
    .args(files)
    .stdin(Stdio::null())
    .stdout(Stdio::null())
    .stderr(Stdio::null());
  command
}

impl Engine {
  /// Prepare an app that is new or has a new version.
  pub(super) fn prepare(self: &Arc<Self>, package: &str) {
    let (engine, name) = (self.clone(), package.to_string());
    tauri::async_runtime::spawn(async move {
      let _turn = engine.preparer.turn.lock().await;
      // It can be gone by now, and an app that is open prepares itself.
      let Some(package) = engine.library.package(&name) else {
        return;
      };
      let is_open = |package: &Package| {
        let mut entries = package.copies.iter();
        entries.any(|entry| engine.live.state(&entry.id) != AppState::Stopped)
      };
      if is_open(&package) || !engine.is_ready().await {
        return;
      }
      let Ok(files) = engine
        .folders
        .files(&package.package, package.version_code, &package.files)
      else {
        return;
      };
      let worker = engine.clone();
      if let Err(failure) = blocking(move || worker.run_prepare(&name, &files)).await {
        log::warn!("could not prepare an app: {failure}");
      }
    });
  }

  fn run_prepare(&self, name: &str, files: &[PathBuf]) {
    let Some(program) = self.programs.find() else {
      return;
    };
    let began = Instant::now();
    {
      let mut running = lock(&self.preparer.running);
      if self.is_quitting() {
        return;
      }
      match command(&program, self.folders.root(), files).spawn() {
        Ok(child) => *running = Some(child),
        Err(error) => {
          log::warn!("could not prepare {name}: {error}");
          return;
        }
      }
    }
    loop {
      std::thread::sleep(LOOK_EVERY);
      let mut running = lock(&self.preparer.running);
      // The quit has taken it.
      let Some(child) = running.as_mut() else {
        return;
      };
      match child.try_wait() {
        Ok(None) if began.elapsed() < LIMIT => {}
        Ok(Some(status)) if status.success() => {
          log::info!("prepared {name} in {:.1?}", began.elapsed());
          running.take();
          return;
        }
        // The app opens without it too, only slower the first time.
        ended => {
          log::warn!("{name} was not prepared: {ended:?}");
          kill_and_reap(child);
          running.take();
          return;
        }
      }
    }
  }
}
