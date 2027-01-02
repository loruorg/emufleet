//! Setup: the program, and the Android files that BareAPK gets from Google.

use super::abi;
use super::browser;
use super::calls::{self, Platform, SetupEvent};
use super::driver::Driver;
use super::engine::{Engine, blocking, lock};
use super::host::Change;
use super::licence;
use super::model::{Failure, FailureKind, Licence, Setup, Stage, Status};
use super::program::{self, Programs, pins};
use super::work::Work;
use crate::disk::space::{format_bytes, free_space_bytes};
use crate::download::CancellationToken;
use crate::download::throttle::Throttle;
use serde_json::Value;
use std::collections::HashSet;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::{mpsc, watch};

/// Left free on the disk after setup.
const SPARE_BYTES: u64 = 500 * 1024 * 1024;
const ASK_AGAIN: Duration = Duration::from_millis(100);
/// A rate over less time jumps too much to read.
const RATE_OVER: Duration = Duration::from_secs(1);

/// The one setup that can run, and what is known about the Android files.
#[derive(Debug, Default)]
pub struct Job {
  state: Mutex<Setup>,
  /// The task that runs. Held while it begins and ends, so nobody asks a task
  /// that is about to go.
  pub(super) work: Mutex<Option<Work>>,
  /// Entries that the windows show as "setting up".
  pub(super) told: Mutex<HashSet<String>>,
  /// Counts the changes of what apps wait for.
  pub(super) changes: watch::Sender<u64>,
  /// Kept once they are installed.
  pub(super) platform: Mutex<Option<Platform>>,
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

/// How far the work is, for the windows.
#[derive(Debug, Default)]
pub struct Steps(Mutex<(Meter, Throttle)>);

impl Steps {
  /// The step to tell, or `None` when the last one was a moment ago.
  fn at(&self, stage: Stage, done: u64, total: u64) -> Option<Setup> {
    let mut steps = lock(&self.0);
    let is_new = steps.0.stage != Some(stage);
    let step = steps.0.at(Instant::now(), stage, done, total);
    (steps.1.due() || is_new || done == total).then_some(step)
  }

  pub fn interrupt(&self) -> Setup {
    lock(&self.0).0.interrupt()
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
    // Without the program nobody knows yet if a browser is here.
    let (browser_bytes, browser_terms) = if has_program {
      let browser = platform.browser_to_get();
      (
        browser.and_then(|browser| browser.download_size),
        browser.and_then(|browser| browser.terms.clone()),
      )
    } else if browser::is_for_installed_ones() {
      (None, None)
    } else {
      let browser = &pins().browser;
      (Some(browser.download), Some(browser.terms.clone()))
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
      browser_bytes,
      browser_terms,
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
  pub(super) async fn platform(&self) -> Result<Platform, Failure> {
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

  /// Google's license for the Android files, to read before setup.
  pub async fn licence(&self) -> Result<Licence, Failure> {
    licence::fetch().await.map_err(|detail| {
      Failure::new(
        FailureKind::Network,
        "The license could not be loaded. Check the internet connection and try again.",
      )
      .detail(detail)
    })
  }

  pub(super) fn report(&self, setup: Setup) {
    *lock(&self.setup.state) = setup.clone();
    if let Some(host) = self.host() {
      host.tell(Change::Setup(setup));
    }
  }

  /// One round of the work: get everything that is missing now.
  pub(super) async fn set_up(
    self: &Arc<Self>,
    cancel: &CancellationToken,
    steps: &Steps,
  ) -> Result<(), Failure> {
    let is_stopped = || cancel.is_cancelled() || self.library.wish().is_none();
    let stopped = || Failure::cancelled("The download was stopped.");
    if is_stopped() {
      return Err(stopped());
    }
    self
      .install_program(cancel, |done, total| {
        self.step(steps, Stage::Program, done, total);
      })
      .await?;
    let driver = self.driver().await?;
    // Names and pictures need no download, and the processor types of the
    // apps count for it.
    self.fill_in().await;
    let mut platform = calls::platform(&driver, None).await?;
    let mut asked: Vec<&'static str> = Vec::new();
    let mut is_first = true;
    let mut warning: Option<String> = None;
    loop {
      let mut there = platform.abis.clone();
      if platform.installed {
        self.has(&platform);
      } else {
        // It comes with the files.
        there.push(abi::FIRST.to_string());
      }
      let mut abi = self.next_abi(&there, &asked);
      if platform.installed {
        let wants_browser = self.lacks_browser(&platform);
        // What does not come now comes at the next start of EmuFleet.
        let has_news = platform.has_news() && is_first;
        if abi.is_none() && !wants_browser && !has_news {
          return Ok(());
        }
        // Each download has the browser with it.
        if abi.is_none() && !is_first {
          return Err(calls::no_browser(&warning.unwrap_or_default()));
        }
        // The apps that can open now do not wait for the others.
        let engine = self.clone();
        tauri::async_runtime::spawn(async move { engine.prepare_all().await });
      } else if self.can_one_open_with(&there) {
        abi = None;
      }
      if !platform.installed && !is_first {
        return Err(Failure::other(
          "The Android files are not complete after the download. Try again.",
        ));
      }
      // A cancel until here has nothing to stop at BareAPK.
      if is_stopped() {
        return Err(stopped());
      }
      asked.extend(abi);
      (platform, warning) = self.download(&driver, abi, cancel, steps).await?;
      is_first = false;
    }
  }

  /// Apps can start with these files.
  fn has(&self, platform: &Platform) {
    self.keep_platform(platform);
    self.clear_failures(platform);
    self.tell_setting_up();
  }

  fn step(&self, steps: &Steps, stage: Stage, done: u64, total: u64) {
    if let Some(step) = steps.at(stage, done, total) {
      self.report(step);
    }
  }

  /// Get the Android files, or the libraries for one more processor type, and
  /// the browser when there is none. Answers also why something is not there.
  async fn download(
    &self,
    driver: &Driver,
    abi: Option<&str>,
    cancel: &CancellationToken,
    steps: &Steps,
  ) -> Result<(Platform, Option<String>), Failure> {
    let android = pins().android;
    let before = calls::platform(driver, abi).await?;
    let files = if before.installed {
      0
    } else {
      before.download_size.unwrap_or(android.download) + android.installed
    };
    // The browser is on the disk packed and unpacked for a moment.
    let browser = before
      .browser_to_get()
      .map_or(0, |browser| browser.download_size.unwrap_or_default() * 4);
    self.check_space(files + browser).await?;
    if cancel.is_cancelled() {
      return Err(Failure::cancelled("The download was stopped."));
    }
    let (sender, mut events) = mpsc::unbounded_channel::<Value>();
    let setup = calls::setup(driver, abi, sender);
    tokio::pin!(setup);
    let mut is_stopped = false;
    let mut warning = None;
    loop {
      tokio::select! {
        // The request goes out before anything can cancel it.
        biased;
        result = &mut setup => {
          // The last word can come together with the answer.
          while let Ok(event) = events.try_recv() {
            if let Ok(SetupEvent::Finished { warning: said }) = serde_json::from_value(event) {
              warning = said;
            }
          }
          if let Some(warning) = &warning {
            log::warn!("setup: {warning}");
          }
          return result.map(|platform| (platform, warning));
        }
        Some(event) = events.recv() => match serde_json::from_value(event) {
          Ok(SetupEvent::Download { done, total }) => self.step(steps, Stage::Download, done, total),
          Ok(SetupEvent::Verify { done, total }) => self.step(steps, Stage::Verify, done, total),
          Ok(SetupEvent::Unpack { done, total }) => self.step(steps, Stage::Unpack, done, total),
          Ok(SetupEvent::Interrupted) => self.report(steps.interrupt()),
          // The other setup downloads the same files. Its steps are not ours,
          // so they stay out of the meter.
          Ok(SetupEvent::Waiting) => self.report(Setup::Running {
            stage: Stage::Download,
            done: 0,
            total: 0,
            rate: None,
            offline: false,
          }),
          Ok(SetupEvent::Prepare) => self.step(steps, Stage::Prepare, 0, 0),
          Ok(SetupEvent::Finished { warning: said }) => warning = said,
          Ok(SetupEvent::Other) => {}
          Err(error) => log::warn!("a step of setup cannot be read: {error}"),
        },
        () = cancel.cancelled(), if !is_stopped => {
          is_stopped = calls::cancel_setup(driver).await?;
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

  /// What setup got does not update itself: old browsers have known holes, and
  /// a newer BareAPK can use more. Get it in the background.
  pub(super) async fn renew_files(self: &Arc<Self>) {
    if self.programs.find().is_none() || !self.folders.has_android_files() {
      return;
    }
    if self.platform().await.is_ok_and(|it| it.has_news()) {
      self.go_on(None);
    }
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
    // Without the files nobody has set the apps up yet. With them, a program
    // that is gone comes back too.
    if !self.folders.has_android_files() {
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
