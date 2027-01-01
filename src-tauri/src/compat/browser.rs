//! Apps with web pages. BareAPK shows those in a browser of this computer,
//! and setup gets one when there is none.

use super::calls::{self, Platform};
use super::engine::Engine;
use super::host::Change;
use super::library::Found;
use super::model::{AppState, FailureKind, Problem, Setup};
use std::sync::Arc;
use std::time::Duration;

/// What an app needs, by the name that BareAPK gives it.
pub const BROWSER: &str = "browser";

const LOOK_EVERY: Duration = Duration::from_millis(100);

impl Engine {
  /// An app of the library has shown a web page, and the browser for it is
  /// missing.
  pub(super) fn lacks_browser(&self, platform: &Platform) -> bool {
    platform.browser_to_get().is_some() && self.library.packages().iter().any(|p| p.needs_browser)
  }

  /// A running app has a web page and no browser to show it, so the page is
  /// empty. Get a browser, and open the app again.
  pub(super) async fn bring_browser(self: Arc<Self>, found: Found) {
    let id = &found.entry.id;
    let package = &found.package;
    self
      .library
      .needs_browser(&package.package, package.build());
    // A person can have removed theirs since the last look.
    self.setup.forget_platform();
    let platform = match self.platform().await {
      Ok(platform) => platform,
      Err(failure) => {
        log::warn!("a browser cannot be looked for: {failure}");
        return;
      }
    };
    if platform.has_browser() {
      return;
    }
    let can_get = platform.browser_to_get().is_some();
    if can_get {
      self.go_on(None);
    }
    // Whoever has opened the app hears first that it is there.
    while self.live.state(id) == AppState::Starting {
      tokio::time::sleep(LOOK_EVERY).await;
    }
    if self.live.state(id) != AppState::Running {
      return;
    }
    if let Err(failure) = self.close(id).await {
      log::warn!("an app that waits for a browser did not close: {failure}");
      return;
    }
    if !can_get {
      self.ask_for_browser(&found);
      return;
    }
    self.until_set_up(id).await;
    let is_there = self.platform().await.is_ok_and(|p| p.has_browser());
    if self.is_quitting() {
      return;
    }
    if !is_there {
      // It came, and it does not run on this computer.
      if matches!(self.setup.state(), Setup::Failed { failure } if failure.kind == FailureKind::BrowserMissing)
      {
        self.ask_for_browser(&found);
      }
      return;
    }
    if let Err(failure) = self.open(id).await {
      log::warn!("an app that got its browser did not open again: {failure}");
    }
  }

  /// Setup cannot get a browser here, so a person has to install one.
  fn ask_for_browser(&self, found: &Found) {
    let id = &found.entry.id;
    let failure = calls::install_browser();
    log::warn!("there is no browser for this computer to get");
    self
      .library
      .note(id, |entry| entry.failure = Some(failure.clone()));
    self.tell(id);
    if let Some(host) = self.host() {
      host.tell(Change::Problem(Problem {
        app_id: Some(id.clone()),
        name: found.name().to_string(),
        failure,
      }));
    }
  }

  /// The browser that setup got does not update itself, and old ones have
  /// known holes. Get the newer one in the background.
  pub(super) async fn renew_browser(self: &Arc<Self>) {
    if self.programs.find().is_none() || !self.folders.has_android_files() {
      return;
    }
    if self
      .platform()
      .await
      .is_ok_and(|platform| platform.has_old_browser())
    {
      self.go_on(None);
    }
  }
}

/// Some Linux systems give only browsers that were installed the rights for
/// their sandbox, so setup gets none there.
pub fn is_for_installed_ones() -> bool {
  cfg!(target_os = "linux")
    && std::fs::read_to_string("/proc/sys/kernel/apparmor_restrict_unprivileged_userns")
      .is_ok_and(|text| text.trim() == "1")
}
