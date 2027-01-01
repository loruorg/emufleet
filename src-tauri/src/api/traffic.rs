//! The last requests the server answered, for the UI.
//!
//! A row holds the method, the path, the MCP tool name, the status and the
//! duration. Never a body, a header, a query string, a token or shell text.

use serde::Serialize;
use std::collections::VecDeque;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};

/// Rows kept for `api_recent_requests`.
pub const RECENT_CAPACITY: usize = 50;

/// Longest path kept in a row. A longer one is cut, never stored whole.
const MAX_PATH_CHARS: usize = 200;

/// One answered request. Also the payload of the `api-request` event.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RequestRow {
  /// RFC 3339, when the request arrived.
  pub at: String,
  pub method: String,
  /// The URI path only. The query string is dropped.
  pub path: String,
  /// The MCP tool a `tools/call` ran, when there was one.
  pub tool: Option<String>,
  pub status: u16,
  pub ms: u64,
}

impl RequestRow {
  pub fn new(method: &str, path: &str, tool: Option<String>, status: u16, ms: u64) -> Self {
    Self {
      at: chrono::Utc::now().to_rfc3339(),
      method: method.to_string(),
      path: path.chars().take(MAX_PATH_CHARS).collect(),
      tool,
      status,
      ms,
    }
  }
}

/// A bounded ring of recent rows, and a count of every request ever answered.
pub struct RequestLog {
  capacity: usize,
  rows: Mutex<VecDeque<RequestRow>>,
  served: AtomicU64,
}

impl Default for RequestLog {
  fn default() -> Self {
    Self::with_capacity(RECENT_CAPACITY)
  }
}

impl RequestLog {
  pub fn with_capacity(capacity: usize) -> Self {
    Self {
      capacity: capacity.max(1),
      rows: Mutex::new(VecDeque::with_capacity(capacity.max(1))),
      served: AtomicU64::new(0),
    }
  }

  pub fn record(&self, row: RequestRow) {
    self.served.fetch_add(1, Ordering::Relaxed);
    if let Ok(mut rows) = self.rows.lock() {
      while rows.len() >= self.capacity {
        rows.pop_front();
      }
      rows.push_back(row);
    }
  }

  /// Oldest first.
  pub fn recent(&self) -> Vec<RequestRow> {
    self
      .rows
      .lock()
      .map(|rows| rows.iter().cloned().collect())
      .unwrap_or_default()
  }

  pub fn served(&self) -> u64 {
    self.served.load(Ordering::Relaxed)
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  fn row(n: u64) -> RequestRow {
    RequestRow::new("GET", &format!("/v1/{n}"), None, 200, n)
  }

  #[test]
  fn the_ring_keeps_only_the_newest_rows() {
    let log = RequestLog::with_capacity(3);
    for n in 0..10 {
      log.record(row(n));
    }
    let kept: Vec<u64> = log.recent().iter().map(|r| r.ms).collect();
    assert_eq!(kept, vec![7, 8, 9]);
    assert_eq!(log.served(), 10, "the counter counts every request");
  }

  #[test]
  fn the_default_ring_holds_fifty() {
    let log = RequestLog::default();
    for n in 0..(RECENT_CAPACITY as u64 + 25) {
      log.record(row(n));
    }
    assert_eq!(log.recent().len(), RECENT_CAPACITY);
  }

  #[test]
  fn a_long_path_is_cut() {
    let long = "/".repeat(1000);
    assert_eq!(
      RequestRow::new("GET", &long, None, 404, 0).path.len(),
      MAX_PATH_CHARS
    );
  }

  #[test]
  fn a_row_serialises_with_the_documented_keys() {
    let value = serde_json::to_value(RequestRow::new(
      "POST",
      "/mcp",
      Some("list_computer_apps".into()),
      200,
      3,
    ))
    .expect("serialise");
    let mut keys: Vec<&str> = value
      .as_object()
      .expect("object")
      .keys()
      .map(String::as_str)
      .collect();
    keys.sort_unstable();
    assert_eq!(keys, ["at", "method", "ms", "path", "status", "tool"]);
  }
}
