//! Setup: the program, and the Android files that BareAPK gets from Google.

use super::calls::{self, Platform, SetupEvent};
use super::engine::{Engine, blocking, lock};
use super::host::Change;
use super::model::{Failure, FailureKind, Licence, Setup, Stage, Status};
use super::program::{self, Programs, pins};
use crate::sdk::installer::{CancellationToken, format_bytes, free_space_bytes};
use crate::sdk::repository::fetch_main_manifest;
use crate::sdk::throttle::Throttle;
use serde_json::Value;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::mpsc;

const LICENSE_ID: &str = "android-sdk-license";
/// Left free on the disk after setup.
const SPARE_BYTES: u64 = 500 * 1024 * 1024;
const ASK_AGAIN: Duration = Duration::from_millis(100);
/// A rate over less time jumps too much to read.
const RATE_OVER: Duration = Duration::from_secs(1);

/// The one setup that can run, and what is known about the Android files.
#[derive(Debug, Default)]
pub struct Job {
  state: Mutex<Setup>,
  cancel: Mutex<Option<CancellationToken>>,
  /// Kept once they are installed.
  platform: Mutex<Option<Platform>>,
  /// Held during a download of the program.
  installing: tokio::sync::Mutex<()>,
}

impl Job {
  pub fn state(&self) -> Setup {
    lock(&self.state).clone()
  }

  /// The Android files are gone or old: look again.
  pub fn forget_platform(&self) {
    lock(&self.platform).take();
  }
}

/// Turns the counts of a download into bytes a second.
#[derive(Debug, Default)]
struct Meter {
  stage: Option<Stage>,
  since: Option<(Instant, u64)>,
  rate: Option<u64>,
  /// The last counts, for a download that is interrupted.
  done: u64,
  total: u64,
}

impl Meter {
  fn at(&mut self, now: Instant, stage: Stage, done: u64, total: u64) -> Setup {
    if self.stage != Some(stage) {
      *self = Self {
        stage: Some(stage),
        ..Self::default()
      };
    }
    if matches!(stage, Stage::Program | Stage::Download) {
      match self.since {
        Some((then, before)) if done >= before => {
          let passed = now.duration_since(then);
          if passed >= RATE_OVER {
            let bytes = u128::from(done - before) * 1000 / passed.as_millis().max(1);
            self.rate = u64::try_from(bytes).ok();
            self.since = Some((now, done));
          }
        }
        // A download that goes on does not start at zero.
        _ => self.since = Some((now, done)),
      }
    }
    (self.done, self.total) = (done, total);
    Setup::Running {
      stage,
      done,
      total,
      rate: self.rate,
      offline: false,
    }
  }

  /// The connection is lost: the counts stay, and the rate begins anew.
  fn interrupt(&mut self) -> Setup {
    (self.since, self.rate) = (None, None);
    Setup::Running {
      stage: self.stage.unwrap_or(Stage::Download),
      done: self.done,
      total: self.total,
      rate: None,
      offline: true,
    }
  }
}

impl Engine {
  pub async fn status(self: &Arc<Self>) -> Status {
    let obstacle = program::obstacle();
    // A program that cannot start is none.
    let program = self.programs.find().filter(|_| obstacle.is_none());
    let has_program = program.is_some();
    let mut setup = self.setup.state();
    if let Some(failure) = &obstacle {
      setup = Setup::Failed {
        failure: failure.clone(),
      };
    }
    let platform = if has_program {
      self.platform().await.unwrap_or_else(|failure| {
        log::warn!("the Android files cannot be looked at: {failure}");
        if matches!(setup, Setup::Idle | Setup::Done) {
          setup = Setup::Failed { failure };
        }
        Platform::default()
      })
    } else {
      Platform::default()
    };
    let program_bytes = match Programs::pin() {
      Some(pin) if !has_program => pin.size,
      _ => 0,
    };
    let android = pins().android;
    // Without the program nobody can ask, but the files say it.
    let android_bytes = if !has_program && self.folders.has_android_files() {
      0
    } else {
      platform.download_size.unwrap_or(android.download)
    };
    let root = self.folders.root().to_path_buf();
    Status {
      ready: platform.installed,
      supported: obstacle.is_none() && (has_program || Programs::pin().is_some()),
      download_bytes: Some(if platform.installed {
        0
      } else {
        program_bytes + android_bytes
      }),
      installed_bytes: Some(android.installed),
      free_bytes: blocking(move || free_space_bytes(&root))
        .await
        .ok()
        .flatten(),
      abis: platform.abis,
      version: program.map(|program| program.version),
      setup,
    }
  }

  /// Apps can start now.
  pub(super) async fn is_ready(&self) -> bool {
    self.programs.find().is_some()
      && self
        .platform()
        .await
        .is_ok_and(|platform| platform.installed)
  }

  /// The Android files, as BareAPK sees them.
  async fn platform(&self) -> Result<Platform, Failure> {
    if let Some(platform) = lock(&self.setup.platform).clone() {
      return Ok(platform);
    }
    let platform = calls::platform(&*self.driver().await?, None).await?;
    self.keep_platform(&platform);
    Ok(platform)
  }

  fn keep_platform(&self, platform: &Platform) {
    if platform.installed {
      *lock(&self.setup.platform) = Some(platform.clone());
    }
  }

  /// Google's license for the Android files. EmuFleet reads it from the list
  /// that also has the emulator, so a person can read it before setup.
  pub async fn licence(&self) -> Result<Licence, Failure> {
    let offline = |detail: String| {
      Failure::new(
        FailureKind::Network,
        "The license could not be loaded. Check the internet connection and try again.",
      )
      .detail(detail)
    };
    let manifest = fetch_main_manifest().await.map_err(offline)?;
    let licence = manifest
      .licenses
      .into_iter()
      .find(|licence| licence.id == LICENSE_ID)
      .ok_or_else(|| offline(format!("the list has no {LICENSE_ID}")))?;
    Ok(Licence {
      id: licence.id,
      text: licence.text,
    })
  }

  fn report(&self, setup: Setup) {
    *lock(&self.setup.state) = setup.clone();
    if let Some(host) = self.host() {
      host.tell(Change::Setup(setup));
    }
  }

  /// Get what is missing. It answers at once, and events tell the rest.
  pub fn start_setup(
    self: &Arc<Self>,
    accept_licence: bool,
    abi: Option<String>,
  ) -> Result<(), Failure> {
    if let Some(obstacle) = program::obstacle() {
      return Err(obstacle);
    }
    if !accept_licence {
      return Err(Failure::other(
        "Accept Google's license first. The Android files come with it.",
      ));
    }
    let cancel = CancellationToken::new();
    {
      let mut state = lock(&self.setup.state);
      if matches!(*state, Setup::Running { .. }) {
        return Ok(());
      }
      *state = Setup::Running {
        stage: Stage::Program,
        done: 0,
        total: 0,
        rate: None,
        offline: false,
      };
      *lock(&self.setup.cancel) = Some(cancel.clone());
    }
    self.report(self.setup.state());
    let engine = self.clone();
    tauri::async_runtime::spawn(async move {
      let result = engine.set_up(&cancel, abi.as_deref()).await;
      lock(&engine.setup.cancel).take();
      match result {
        Ok(platform) => {
          engine.keep_platform(&platform);
          engine.clear_failures(&platform);
          engine.report(Setup::Done);
          engine.fill_in().await;
        }
        Err(failure) if failure.kind == FailureKind::Cancelled => engine.report(Setup::Idle),
        Err(failure) => {
          log::warn!("setup has failed: {failure} ({:?})", failure.detail);
          engine.report(Setup::Failed { failure });
        }
      }
    });
    Ok(())
  }

  /// Stop setup. The next one goes on where this one stopped.
  pub fn cancel_setup(&self) {
    if let Some(cancel) = lock(&self.setup.cancel).as_ref() {
      cancel.cancel();
    }
  }

  async fn set_up(
    &self,
    cancel: &CancellationToken,
    abi: Option<&str>,
  ) -> Result<Platform, Failure> {
    let meter = Mutex::new((Meter::default(), Throttle::default()));
    let progress = |stage: Stage, done: u64, total: u64| {
      let step = {
        let mut meter = lock(&meter);
        let is_new = meter.0.stage != Some(stage);
        let step = meter.0.at(Instant::now(), stage, done, total);
        (meter.1.due() || is_new || done == total).then_some(step)
      };
      if let Some(step) = step {
        self.report(step);
      }
    };
    self
      .install_program(cancel, |done, total| progress(Stage::Program, done, total))
      .await?;
    let driver = self.driver().await?;
    let platform = calls::platform(&driver, abi).await?;
    if platform.installed {
      return Ok(platform);
    }
    let android = pins().android;
    let download = platform.download_size.unwrap_or(android.download);
    self.check_space(download + android.installed).await?;
    // A cancel until here has nothing to stop at BareAPK.
    if cancel.is_cancelled() {
      return Err(Failure::cancelled("The download was stopped."));
    }

    let (sender, mut events) = mpsc::unbounded_channel::<Value>();
    let setup = calls::setup(&driver, abi, sender);
    tokio::pin!(setup);
    let mut is_stopped = false;
    loop {
      tokio::select! {
        // The request goes out before anything can cancel it.
        biased;
        result = &mut setup => return result,
        Some(event) = events.recv() => match serde_json::from_value(event) {
          Ok(SetupEvent::Download { done, total }) => progress(Stage::Download, done, total),
          Ok(SetupEvent::Verify { done, total }) => progress(Stage::Verify, done, total),
          Ok(SetupEvent::Unpack { done, total }) => progress(Stage::Unpack, done, total),
          Ok(SetupEvent::Interrupted) => {
            let step = lock(&meter).0.interrupt();
            self.report(step);
          }
          // The other setup downloads the same files. Its steps are not ours,
          // so they stay out of the meter.
          Ok(SetupEvent::Waiting) => self.report(Setup::Running {
            stage: Stage::Download,
            done: 0,
            total: 0,
            rate: None,
            offline: false,
          }),
          Ok(SetupEvent::Prepare) => progress(Stage::Prepare, 0, 0),
          Ok(SetupEvent::Finished { warning }) => {
            if let Some(warning) = warning {
              log::warn!("setup: {warning}");
            }
          }
          Ok(SetupEvent::Other) => {}
          Err(error) => log::warn!("a step of setup cannot be read: {error}"),
        },
        () = cancel.cancelled(), if !is_stopped => {
          is_stopped = calls::cancel_setup(&driver).await?;
          if !is_stopped {
            // BareAPK has not begun yet. Ask again.
            tokio::time::sleep(ASK_AGAIN).await;
          }
        }
      }
    }
  }

  /// Get the pinned program, when it is not here.
  async fn install_program(
    &self,
    cancel: &CancellationToken,
    progress: impl Fn(u64, u64),
  ) -> Result<(), Failure> {
    let _one_download = self.setup.installing.lock().await;
    if self.programs.is_current() || (Programs::pin().is_none() && self.programs.find().is_some()) {
      return Ok(());
    }
    let size = Programs::pin().map_or(0, |pin| pin.size);
    self.check_space(size * 3).await?;
    self.programs.install(cancel, progress).await?;
    self.renew_driver().await;
    Ok(())
  }

  /// After an update of EmuFleet: get the program that belongs to it, without
  /// a question. The one from before runs until the next start.
  pub(super) async fn update_program(&self) {
    if self.programs.is_current() {
      let programs = self.programs.clone();
      if let Err(failure) = blocking(move || programs.discard_old()).await {
        log::warn!("could not remove an old program: {failure}");
      }
      return;
    }
    if self.programs.find().is_none() || !self.folders.has_android_files() {
      return;
    }
    let never = CancellationToken::new();
    match self.install_program(&never, |_, _| {}).await {
      Ok(()) => log::info!("the program for Android apps is {} now", pins().version),
      Err(failure) => log::warn!("the program for Android apps was not updated: {failure}"),
    }
  }

  async fn check_space(&self, needed: u64) -> Result<(), Failure> {
    let root = self.folders.root().to_path_buf();
    let free = blocking(move || free_space_bytes(&root)).await?;
    let needed = needed + SPARE_BYTES;
    match free {
      Some(free) if free < needed => Err(Failure::new(
        FailureKind::DiskSpace,
        format!(
          "This needs {} of free space, and the disk has {}.",
          format_bytes(needed),
          format_bytes(free)
        ),
      )),
      _ => Ok(()),
    }
  }

  /// Apps that waited for setup can start now.
  fn clear_failures(&self, platform: &Platform) {
    let is_over = |failure: &Failure| match failure.kind {
      FailureKind::SetupNeeded => true,
      FailureKind::MissingAbi => failure
        .abi
        .as_ref()
        .is_some_and(|abi| platform.abis.contains(abi)),
      _ => false,
    };
    for id in self.library.clear_failures(is_over) {
      self.tell(&id);
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn an_interrupted_download_keeps_its_place_and_forgets_its_rate() {
    let start = Instant::now();
    let mut meter = Meter::default();
    meter.at(start, Stage::Download, 0, 1000);
    meter.at(start + Duration::from_secs(2), Stage::Download, 400, 1000);
    assert_eq!(
      meter.interrupt(),
      Setup::Running {
        stage: Stage::Download,
        done: 400,
        total: 1000,
        rate: None,
        offline: true,
      }
    );
    // Half a minute without a connection is no slow download.
    let again = meter.at(start + Duration::from_secs(40), Stage::Download, 410, 1000);
    assert!(
      matches!(
        again,
        Setup::Running {
          rate: None,
          offline: false,
          ..
        }
      ),
      "{again:?}"
    );
  }

  #[test]
  fn a_download_that_goes_on_has_an_honest_rate() {
    let mut meter = Meter::default();
    let start = Instant::now();
    let rate = |setup: Setup| match setup {
      Setup::Running { rate, .. } => rate,
      other => panic!("{other:?}"),
    };
    let mb = 1_000_000;
    // 500 MB were there before.
    assert_eq!(
      rate(meter.at(start, Stage::Download, 500 * mb, 700 * mb)),
      None
    );
    let half = start + Duration::from_millis(500);
    assert_eq!(
      rate(meter.at(half, Stage::Download, 505 * mb, 700 * mb)),
      None
    );
    let later = start + Duration::from_secs(2);
    let measured = rate(meter.at(later, Stage::Download, 520 * mb, 700 * mb));
    assert_eq!(measured, Some(10 * mb));
    assert_eq!(rate(meter.at(later, Stage::Unpack, 1, 2)), None);
  }
}
