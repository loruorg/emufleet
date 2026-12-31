//! Apps with web pages. BareAPK shows those in a browser of this computer,
//! and setup gets one when there is none.

use super::calls::Platform;
use super::engine::Engine;
use super::host::Change;
use super::library::Found;
use super::model::{AppState, Failure, FailureKind, Problem};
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
  pub(super) async fn bring_browser(self: Arc<Self>, found: Found, message: String) {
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
    if platform.browser_to_get().is_none() {
      log::warn!("there is no browser for this computer to get");
      if let Some(host) = self.host() {
        host.tell(Change::Problem(Problem {
          app_id: Some(id.clone()),
          name: found.name().to_string(),
          failure: Failure::new(FailureKind::Unsupported, message),
        }));
      }
      return;
    }
    self.go_on(None);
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
    self.until_set_up(id).await;
    let is_there = self.platform().await.is_ok_and(|p| p.has_browser());
    if !is_there || self.is_quitting() {
      return;
    }
    if let Err(failure) = self.open(id).await {
      log::warn!("an app that got its browser did not open again: {failure}");
    }
  }
}
