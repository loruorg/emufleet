//! The HTTP client, and which failures are worth another try.

use std::sync::OnceLock;
use std::time::Duration;

/// Tries before a request is given up.
pub const MAX_ATTEMPTS: u32 = 3;
const BACKOFF_BASE: Duration = Duration::from_millis(500);
const BACKOFF_CAP: Duration = Duration::from_secs(8);
/// From the request to the head of the answer.
pub const SEND_DEADLINE: Duration = Duration::from_secs(45);
const BODY_DEADLINE: Duration = Duration::from_secs(60);
const READ_TIMEOUT: Duration = Duration::from_secs(60);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(30);

/// Why a try did not work.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FetchError {
  /// A 404 or a damaged answer: another try cannot help.
  Permanent(String),
  /// A reset, a stall, a name that was not found or a 5xx.
  Transient(String),
}

impl FetchError {
  pub fn message(&self) -> &str {
    match self {
      Self::Permanent(message) | Self::Transient(message) => message,
    }
  }

  pub fn is_transient(&self) -> bool {
    matches!(self, Self::Transient(_))
  }

  /// The failure for an HTTP status that is no success.
  pub fn status(url: &str, status: reqwest::StatusCode) -> Self {
    let message = format!("download {url}: HTTP {status}");
    let code = status.as_u16();
    if matches!(code, 408 | 425 | 429) || (500..600).contains(&code) {
      Self::Transient(message)
    } else {
      Self::Permanent(message)
    }
  }
}

/// The wait after try `attempt`, which counts from 1. `None` after the last.
pub fn retry_delay(attempt: u32) -> Option<Duration> {
  if attempt == 0 || attempt >= MAX_ATTEMPTS {
    return None;
  }
  let factor = 1u32 << (attempt - 1);
  Some(BACKOFF_CAP.min(BACKOFF_BASE * factor))
}

/// The client of this process. One for all, so connections are used again.
pub fn http_client() -> Result<reqwest::Client, String> {
  static CLIENT: OnceLock<Result<reqwest::Client, String>> = OnceLock::new();
  CLIENT
    .get_or_init(|| {
      reqwest::Client::builder()
        .user_agent(concat!("EmuFleet/", env!("CARGO_PKG_VERSION")))
        .tcp_keepalive(Some(Duration::from_secs(30)))
        .connect_timeout(CONNECT_TIMEOUT)
        .read_timeout(READ_TIMEOUT)
        .pool_idle_timeout(Duration::from_secs(90))
        .build()
        .map_err(|e| format!("http client: {e}"))
    })
    .clone()
}

async fn text_once(url: &str) -> Result<String, FetchError> {
  let client = http_client().map_err(FetchError::Permanent)?;
  let lost = |error: String| FetchError::Transient(format!("download {url}: {error}"));
  let response = tokio::time::timeout(SEND_DEADLINE, client.get(url).send())
    .await
    .map_err(|_| lost(format!("no response within {SEND_DEADLINE:?}")))?
    .map_err(|e| lost(e.to_string()))?;
  if !response.status().is_success() {
    return Err(FetchError::status(url, response.status()));
  }
  tokio::time::timeout(BODY_DEADLINE, response.text())
    .await
    .map_err(|_| lost(format!("the answer took longer than {BODY_DEADLINE:?}")))?
    .map_err(|e| lost(e.to_string()))
}

/// A small text, such as a list.
pub async fn text(url: &str) -> Result<String, String> {
  let mut attempt = 1;
  loop {
    let error = match text_once(url).await {
      Ok(text) => return Ok(text),
      Err(error) => error,
    };
    match retry_delay(attempt).filter(|_| error.is_transient()) {
      Some(delay) => tokio::time::sleep(delay).await,
      None => return Err(error.message().to_string()),
    }
    attempt += 1;
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn the_wait_gets_longer_and_then_it_is_over() {
    assert_eq!(retry_delay(0), None);
    assert_eq!(retry_delay(1), Some(BACKOFF_BASE));
    assert_eq!(retry_delay(2), Some(BACKOFF_BASE * 2));
    assert_eq!(retry_delay(MAX_ATTEMPTS), None);
  }

  #[test]
  fn only_a_passing_status_is_worth_another_try() {
    let is_transient = |code: u16| {
      let status = reqwest::StatusCode::from_u16(code).expect("status");
      FetchError::status("x", status).is_transient()
    };
    for code in [408, 425, 429, 500, 503] {
      assert!(is_transient(code), "{code}");
    }
    for code in [400, 403, 404, 410] {
      assert!(!is_transient(code), "{code}");
    }
  }
}
