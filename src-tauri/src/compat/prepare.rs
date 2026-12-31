//! Makes the later starts of an app fast.
//!
//! `bareapk prepare` runs an app without a window and a network and keeps
//! what a start needs. An app that a person adds gets it before its first
//! open. One that an agent adds never runs before somebody opens it, so it
//! gets it after its first close. It happens in the background, for one app
//! at a time and with a low priority. Nothing waits for it: an app that is
//! opened meanwhile starts at once.

use super::engine::{Engine, blocking, lock};
use super::files::Build;
use super::model::AppState;
use super::program::Program;
use crate::apps::install::Staging;
use crate::runtime::proc::{kill_and_reap, user_command, wait_until};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// BareAPK needs a minute for each of three runs at most.
const LIMIT: Duration = Duration::from_secs(200);
const STOP_LIMIT: Duration = Duration::from_millis(500);
const LOOK_EVERY: Duration = Duration::from_millis(200);

#[derive(Debug, Default)]
pub struct Preparer {
  /// Held by the app that has its turn.
  turn: tokio::sync::Mutex<()>,
  running: Mutex<Option<Run>>,
}

#[derive(Debug)]
struct Run {
  package: String,
  build: Build,
  child: Child,
  /// The data of the run. BareAPK has no time to remove it when it is ended.
  /// It goes after the child, which has files of it open.
  _temp: Staging,
}

impl Preparer {
  /// End the run that is under way, for the quit.
  pub fn stop(&self) {
    end(lock(&self.running).take());
  }

  /// End the run of an app whose files are about to go. The one of the build
  /// that stays goes on.
  pub fn leave(&self, package: &str, stays: Option<Build>) {
    let mut running = lock(&self.running);
    if running
      .as_ref()
      .is_some_and(|run| run.package == package && Some(run.build) != stays)
    {
      end(running.take());
    }
  }
}

fn end(run: Option<Run>) {
  if let Some(mut run) = run {
    let _ = run.child.kill();
    let _ = wait_until(&mut run.child, STOP_LIMIT);
  }
}

fn command(program: &Program, data: &Path, files: &[PathBuf], temp: &Path) -> Command {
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
    .envs(["TMPDIR", "TEMP", "TMP"].map(|name| (name, temp)))
    .stdin(Stdio::null())
    .stdout(Stdio::null())
    .stderr(Stdio::null());
  command
}

impl Engine {
  /// Prepare a build that may run and can, once.
  pub(super) async fn prepare_once(self: &Arc<Self>, name: &str) {
    let _turn = self.preparer.turn.lock().await;
    let Some(package) = self.library.package(name) else {
      return;
    };
    let mut entries = package.copies.iter();
    let is_open = entries.any(|entry| self.live.state(&entry.id) != AppState::Stopped);
    if package.prepared || is_open || package.waits_for_open || !self.is_ready().await {
      return;
    }
    // Without its libraries it cannot run. They come with the next setup.
    if self.lacks_something(package.machine_code()).await {
      return;
    }
    let Ok(files) = self.folders.files(name, package.build(), &package.files) else {
      return;
    };
    let (engine, app) = (self.clone(), name.to_string());
    let build = package.build();
    match blocking(move || engine.run_prepare(&app, build, &files)).await {
      // A failure is no reason to try after each close.
      Ok(true) => self.library.is_prepared(name, package.build()),
      Ok(false) => {}
      Err(failure) => log::warn!("could not prepare {name}: {failure}"),
    }
  }

  /// True when it came to an end, good or bad.
  fn run_prepare(&self, name: &str, build: Build, files: &[PathBuf]) -> bool {
    let Some(program) = self.programs.find() else {
      return false;
    };
    let began = Instant::now();
    {
      let mut running = lock(&self.preparer.running);
      if self.is_quitting() {
        return false;
      }
      let begun = Staging::create()
        .map_err(|error| error.to_string())
        .and_then(|temp| {
          let mut command = command(&program, self.folders.root(), files, &temp.path);
          let child = command.spawn().map_err(|error| error.to_string())?;
          Ok((child, temp))
        });
      match begun {
        Ok((child, temp)) => {
          *running = Some(Run {
            package: name.to_string(),
            build,
            child,
            _temp: temp,
          });
        }
        Err(error) => {
          log::warn!("could not prepare {name}: {error}");
          return true;
        }
      }
    }
    loop {
      std::thread::sleep(LOOK_EVERY);
      let mut running = lock(&self.preparer.running);
      // The quit has taken it, or the files of the app go.
      let Some(Run { child, .. }) = running.as_mut() else {
        return false;
      };
      match child.try_wait() {
        Ok(None) if began.elapsed() < LIMIT => {}
        Ok(Some(status)) if status.success() => {
          log::info!("prepared {name} in {:.1?}", began.elapsed());
          running.take();
          return true;
        }
        // The app opens without it too, only slower the first time.
        ended => {
          log::warn!("{name} was not prepared: {ended:?}");
          kill_and_reap(child);
          running.take();
          return true;
        }
      }
    }
  }
}
