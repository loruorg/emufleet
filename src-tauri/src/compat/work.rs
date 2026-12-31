//! The work that brings what the apps need, from the wish of a person to its
//! end.
//!
//! An app that a person drops, a tap on the setup button and a start of
//! EmuFleet with an open wish all come here. One task does the work in
//! rounds, and each round gets everything that is missing when it begins
//! ([`Engine::set_up`]). Who asks meanwhile gets one more round, so nothing
//! downloads twice and no app is forgotten.
//!
//! The wish is in the library until the work has ended well or a person has
//! stopped it. So it outlives a quit, a crash and a failure.

use super::abi;
use super::calls::Platform;
use super::engine::{Engine, lock};
use super::library::{Found, Package};
use super::model::{Failure, FailureKind, Setup, Stage, Target};
use super::program::{self, Programs};
use super::setup::Steps;
use crate::sdk::installer::CancellationToken;
use std::net::UdpSocket;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::Notify;

/// Between two tries without a network. BareAPK has tried for a minute by
/// then.
const FIRST_PAUSE: Duration = Duration::from_secs(3);
const LONGEST_PAUSE: Duration = Duration::from_secs(60);
const LOOK_EVERY: Duration = Duration::from_secs(1);

/// The task that runs.
#[derive(Debug, Default)]
pub struct Work {
  cancel: CancellationToken,
  /// Counts who has asked, so a round knows if it was the last one.
  asks: u64,
  /// Ends a wait for the network.
  asked: Arc<Notify>,
}

impl Engine {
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
    let abi = match &abi {
      Some(name) => Some(abi::offered(name).ok_or_else(|| {
        Failure::other(format!(
          "There is no download for the processor type {name}."
        ))
      })?),
      None => None,
    };
    self.go_on(abi);
    Ok(())
  }

  /// Have the work done: now, or after the round that runs.
  pub(super) fn go_on(self: &Arc<Self>, abi: Option<&str>) {
    {
      let mut work = lock(&self.setup.work);
      self.library.want_setup(abi);
      if let Some(work) = work.as_mut() {
        work.asks += 1;
        work.asked.notify_one();
      } else {
        *work = Some(Work::default());
        self.report(Setup::Running {
          stage: Stage::Program,
          done: 0,
          total: 0,
          rate: None,
          offline: false,
        });
        tauri::async_runtime::spawn(self.clone().work());
      }
    }
    self.tell_setting_up();
  }

  /// A person stops setup. The next one goes on where this one stopped.
  pub fn cancel_setup(&self) {
    let work = lock(&self.setup.work);
    self.library.forget_wish();
    match work.as_ref() {
      Some(work) => work.cancel.cancel(),
      // Nothing tries again at the next start.
      None if matches!(self.setup.state(), Setup::Failed { .. }) => self.report(Setup::Idle),
      None => {}
    }
  }

  async fn work(self: Arc<Self>) {
    let steps = Steps::default();
    let mut pause = FIRST_PAUSE;
    let is_done = loop {
      let turn = lock(&self.setup.work)
        .as_ref()
        .map(|work| (work.cancel.clone(), work.asks, work.asked.clone()));
      let Some((cancel, asks, asked)) = turn else {
        return;
      };
      let result = self.set_up(&cancel, &steps).await;
      if let Err(failure) = &result
        && failure.is_passing()
        && !self.is_quitting()
      {
        log::info!("setup waits for the network: {:?}", failure.detail);
        self.report(steps.interrupt());
        tokio::select! {
          () = cancel.cancelled() => {}
          () = asked.notified() => {}
          () = until_worth_a_try(pause) => {}
        }
        pause = (pause * 2).min(LONGEST_PAUSE);
        continue;
      }
      if let Some(is_done) = self.finish(result, asks) {
        break is_done;
      }
    };
    self.tell_setting_up();
    if is_done {
      self.prepare_all().await;
    }
  }

  /// End the work, unless somebody has asked since this round began. Answers
  /// whether it ended well, and `None` for one more round.
  fn finish(&self, result: Result<(), Failure>, asks: u64) -> Option<bool> {
    let mut work = lock(&self.setup.work);
    if let Some(work) = work.as_mut()
      && work.asks != asks
      && !self.is_quitting()
    {
      // They asked after the stop, so the stop is not about them.
      if work.cancel.is_cancelled() {
        work.cancel = CancellationToken::new();
      }
      return None;
    }
    *work = None;
    let end = match result {
      Ok(()) => {
        self.library.forget_wish();
        Setup::Done
      }
      Err(failure) if failure.kind == FailureKind::Cancelled || self.is_quitting() => Setup::Idle,
      Err(failure) => {
        log::warn!("setup has failed: {failure} ({:?})", failure.detail);
        Setup::Failed { failure }
      }
    };
    let is_done = end == Setup::Done;
    self.report(end);
    Some(is_done)
  }

  // -------------------------------------------------------------------------
  // What it means for an app
  // -------------------------------------------------------------------------

  /// Something is missing that setup can bring, for an app with this machine
  /// code.
  pub(super) async fn lacks_something(&self, abis: &[String]) -> bool {
    if program::obstacle().is_some() {
      return false;
    }
    if self.programs.find().is_none() {
      return Programs::pin().is_some();
    }
    match self.platform().await {
      Ok(platform) => !platform.installed || abi::missing(abis, &platform.abis).is_some(),
      Err(failure) => {
        log::warn!("the Android files cannot be looked at: {failure}");
        false
      }
    }
  }

  /// The work brings what this entry needs, and it is not there yet.
  pub(super) fn is_setting_up(&self, found: &Found) -> bool {
    let is_elsewhere = matches!(found.entry.options.target, Target::Device { .. });
    if is_elsewhere || !matches!(self.setup.state(), Setup::Running { .. }) {
      return false;
    }
    let platform = lock(&self.setup.platform).clone();
    let is_first = platform.is_none();
    let waits_for_browser = |platform: &Platform| platform.browser_to_get().is_some();
    if found.package.needs_browser && platform.as_ref().is_some_and(waits_for_browser) {
      return true;
    }
    let there = platform.map_or_else(|| vec![abi::FIRST.to_string()], |platform| platform.abis);
    match abi::missing(found.package.machine_code(), &there) {
      None => is_first,
      Some(abi) => self.gets(&found.package, abi),
    }
  }

  /// Setup gets the libraries that an app needs when a person has added or
  /// opened it, or has asked for them.
  fn gets(&self, package: &Package, abi: &str) -> bool {
    let is_wished = || self.library.wish().is_some_and(|w| w.abis.contains(abi));
    !package.waits_for_open || is_wished()
  }

  /// The processor type of the next download, when the files have `there`.
  pub(super) fn next_abi(&self, there: &[String], asked: &[&str]) -> Option<&'static str> {
    let wished = self.library.wish().unwrap_or_default().abis;
    let wished = wished.iter().filter_map(|name| abi::offered(name));
    let packages = self.library.packages();
    let needed = packages
      .iter()
      .filter(|package| !package.waits_for_open)
      .filter_map(|package| abi::missing(package.machine_code(), there));
    wished
      .chain(needed)
      .find(|abi| !asked.contains(abi) && !there.iter().any(|known| known == abi))
  }

  /// An app of the library needs no more than these processor types.
  pub(super) fn can_one_open_with(&self, there: &[String]) -> bool {
    let packages = self.library.packages();
    let mut needs = packages
      .iter()
      .map(|package| abi::missing(package.machine_code(), there));
    needs.any(|abi| abi.is_none())
  }

  /// Tell the windows about each entry whose `setting_up` has changed.
  pub(super) fn tell_setting_up(&self) {
    for found in self.library.list() {
      let id = &found.entry.id;
      if self.is_setting_up(&found) != lock(&self.setup.told).contains(id) {
        self.tell(id);
      }
    }
    self.setup.changes.send_modify(|count| *count += 1);
  }

  /// Wait until nothing works on an entry any more.
  pub(super) async fn until_set_up(&self, id: &str) {
    let mut changes = self.setup.changes.subscribe();
    while self.app(id).is_ok_and(|app| app.setting_up) {
      if changes.changed().await.is_err() {
        return;
      }
    }
  }

  /// Prepare each app that nobody has prepared, one after the other.
  pub(super) async fn prepare_all(self: &Arc<Self>) {
    for package in self.library.packages() {
      self.prepare_once(&package.package).await;
    }
  }
}

/// Wait for `pause`, or until a network has come back.
async fn until_worth_a_try(pause: Duration) {
  let end = Instant::now() + pause;
  let mut was_there = has_route();
  while Instant::now() < end {
    tokio::time::sleep(LOOK_EVERY).await;
    let is_there = has_route();
    if is_there && !was_there {
      return;
    }
    was_there = is_there;
  }
}

/// The computer has a way to the internet. It asks only its own table of
/// routes: the addresses are for examples, and nothing is sent to them.
fn has_route() -> bool {
  let leads_to = |from: &str, to: &str| {
    UdpSocket::bind((from, 0))
      .and_then(|socket| socket.connect((to, 9)))
      .is_ok()
  };
  leads_to("0.0.0.0", "192.0.2.1") || leads_to("::", "2001:db8::1")
}
