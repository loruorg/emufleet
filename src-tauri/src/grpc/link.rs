//! The gRPC controller of one emulator instance, connected on first use.

use super::client::Controller;
use super::discovery;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::Mutex;

/// How long an emulator that had no service is left alone before the next
/// try. A device that is still booting can get its service a little later.
const RETRY_AFTER: Duration = Duration::from_secs(5);

enum State {
  Untried,
  Ready(Arc<Controller>),
  Absent { since: Instant },
}

/// The way to one emulator instance's gRPC service, if it has one.
pub struct Link {
  console_port: u16,
  avd_name: String,
  state: Mutex<State>,
}

impl std::fmt::Debug for Link {
  fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    f.debug_struct("Link")
      .field("console_port", &self.console_port)
      .field("avd_name", &self.avd_name)
      .finish_non_exhaustive()
  }
}

impl Link {
  pub fn new(console_port: u16, avd_name: impl Into<String>) -> Self {
    Self {
      console_port,
      avd_name: avd_name.into(),
      state: Mutex::new(State::Untried),
    }
  }

  /// The connected controller. `None` when the emulator has no gRPC service;
  /// the caller then uses adb or the console.
  pub async fn controller(&self) -> Option<Arc<Controller>> {
    let mut state = self.state.lock().await;
    match &*state {
      State::Ready(controller) => return Some(Arc::clone(controller)),
      State::Absent { since } if since.elapsed() < RETRY_AFTER => return None,
      State::Absent { .. } | State::Untried => {}
    }
    let first = matches!(*state, State::Untried);
    let connected = match discovery::find(self.console_port, &self.avd_name) {
      Some(endpoint) => Controller::connect(&endpoint)
        .await
        .map_err(|e| e.to_string()),
      None => Err("the emulator gives no gRPC port".to_string()),
    };
    match connected {
      Ok(controller) => {
        let controller = Arc::new(controller);
        *state = State::Ready(Arc::clone(&controller));
        Some(controller)
      }
      Err(reason) => {
        if first {
          log::info!(
            "{} on {} uses adb and the console for its screen and input: {reason}",
            self.avd_name,
            self.console_port
          );
        }
        *state = State::Absent {
          since: Instant::now(),
        };
        None
      }
    }
  }

  /// Drop the connection after a call failed, so the next call connects
  /// again, after [`RETRY_AFTER`].
  pub async fn reset(&self) {
    *self.state.lock().await = State::Absent {
      since: Instant::now(),
    };
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[tokio::test]
  async fn an_emulator_with_no_discovery_file_has_no_controller() {
    let link = Link::new(5554, "emufleet-link-test-no-such-avd");
    assert!(link.controller().await.is_none());
    // The second call inside the wait does not read the folders again.
    assert!(link.controller().await.is_none());
  }
}
