//! Stop work that a person does not want any more.

use std::sync::Arc;
use tokio::sync::watch;

/// A flag that everything working on one download looks at.
#[derive(Debug, Clone)]
pub struct CancellationToken {
  sender: Arc<watch::Sender<bool>>,
}

impl Default for CancellationToken {
  fn default() -> Self {
    Self::new()
  }
}

impl CancellationToken {
  pub fn new() -> Self {
    let (sender, _) = watch::channel(false);
    Self {
      sender: Arc::new(sender),
    }
  }

  /// Ask for the stop. `send` would change nothing while nobody waits in
  /// [`cancelled`](Self::cancelled).
  pub fn cancel(&self) {
    self.sender.send_replace(true);
  }

  pub fn is_cancelled(&self) -> bool {
    *self.sender.borrow()
  }

  /// Resolves when the stop was asked for, at once when it was before.
  pub async fn cancelled(&self) {
    let mut receiver = self.sender.subscribe();
    if *receiver.borrow() {
      return;
    }
    while receiver.changed().await.is_ok() {
      if *receiver.borrow() {
        return;
      }
    }
    // Nobody can ask any more.
    std::future::pending::<()>().await
  }
}

#[cfg(test)]
mod tests {
  use super::CancellationToken;
  use std::time::Duration;

  #[test]
  fn every_copy_hears_the_stop() {
    let token = CancellationToken::new();
    let copy = token.clone();
    assert!(!token.is_cancelled());
    copy.cancel();
    copy.cancel();
    assert!(token.is_cancelled());
  }

  #[tokio::test]
  async fn a_wait_ends_with_the_stop() {
    let token = CancellationToken::new();
    let waiter = token.clone();
    let waiting = tokio::spawn(async move { waiter.cancelled().await });
    tokio::task::yield_now().await;
    token.cancel();
    let limit = Duration::from_secs(5);
    tokio::time::timeout(limit, waiting)
      .await
      .expect("it ends")
      .expect("join");
    // One that begins after the stop ends at once.
    tokio::time::timeout(limit, token.cancelled())
      .await
      .expect("it ends");
  }
}
