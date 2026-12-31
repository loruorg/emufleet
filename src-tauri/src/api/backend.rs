//! What runs an [`Op`], and what it gives back.
//!
//! The server only knows this trait. The app implements it over the Tauri
//! commands in [`super::app`]; tests implement it with a fake, so every HTTP
//! and JSON-RPC path is testable with no SDK, emulator or window.

use super::tools::Op;
use futures_util::future::BoxFuture;
use serde::Serialize;
use serde_json::Value;

/// The result of an operation.
#[derive(Debug, Clone, PartialEq)]
pub enum Outcome {
  Json(Value),
  /// A PNG or JPEG. `details` carries the size and any saved path.
  Image {
    base64: String,
    mime: &'static str,
    details: Value,
  },
}

/// A failed operation: an HTTP status, a stable snake_case kind, a sentence.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApiError {
  pub status: u16,
  pub kind: String,
  pub message: String,
}

impl ApiError {
  pub fn new(status: u16, kind: &str, message: impl Into<String>) -> Self {
    Self {
      status,
      kind: kind.to_string(),
      message: message.into(),
    }
  }

  pub fn invalid(message: impl Into<String>) -> Self {
    Self::new(400, "invalid_argument", message)
  }

  pub fn not_found(message: impl Into<String>) -> Self {
    Self::new(404, "not_found", message)
  }

  pub fn conflict(message: impl Into<String>) -> Self {
    Self::new(409, "conflict", message)
  }

  pub fn unavailable(message: impl Into<String>) -> Self {
    Self::new(503, "unavailable", message)
  }

  pub fn failed(message: impl Into<String>) -> Self {
    Self::new(500, "failed", message)
  }

  /// Convert any command error. The commands return a `String` or a
  /// `{ kind, message }` struct; both serialise, so one path covers them all.
  pub fn from_command<E: Serialize>(error: E) -> Self {
    match serde_json::to_value(&error) {
      Ok(Value::String(message)) => Self::failed(message),
      Ok(Value::Object(fields)) => {
        let message = fields
          .get("message")
          .and_then(Value::as_str)
          .unwrap_or("The operation failed.")
          .to_string();
        match fields.get("kind").and_then(Value::as_str) {
          Some(kind) => Self::new(status_for_kind(kind), &snake_case(kind), message),
          None => Self::failed(message),
        }
      }
      _ => Self::failed("The operation failed."),
    }
  }

  /// The REST error body.
  pub fn to_json(&self) -> Value {
    serde_json::json!({ "error": { "kind": self.kind, "message": self.message } })
  }
}

impl std::fmt::Display for ApiError {
  fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    f.write_str(&self.message)
  }
}

/// HTTP status for an error kind the command layer reports.
fn status_for_kind(kind: &str) -> u16 {
  match kind {
    "notFound" | "not_found" => 404,
    "notRunning" | "running" | "readOnly" | "wrongState" | "wrongDevice" | "busy"
    | "deviceUnreachable" | "assigned" | "setup_needed" | "missing_abi" | "cancelled"
    | "folder_missing" | "device_missing" | "route_missing" => 409,
    "rejected" | "invalid" | "invalidCoordinate" | "invalidOptions" | "invalidSentence"
    | "not_an_app" => 400,
    "noSdk" | "unreachable" | "network" => 503,
    "timeout" => 504,
    _ => 500,
  }
}

fn snake_case(kind: &str) -> String {
  let mut out = String::with_capacity(kind.len() + 4);
  for c in kind.chars() {
    if c.is_ascii_uppercase() {
      if !out.is_empty() {
        out.push('_');
      }
      out.push(c.to_ascii_lowercase());
    } else {
      out.push(c);
    }
  }
  out
}

/// Runs operations. `Send + Sync` because every request handler shares it.
pub trait Backend: Send + Sync + 'static {
  fn run(&self, op: Op) -> BoxFuture<'_, Result<Outcome, ApiError>>;
}

#[cfg(test)]
mod tests {
  use super::*;

  #[derive(Serialize)]
  #[serde(rename_all = "camelCase")]
  struct Kinded {
    kind: &'static str,
    message: &'static str,
  }

  #[test]
  fn string_errors_become_failures() {
    let e = ApiError::from_command("adb went away".to_string());
    assert_eq!(e.status, 500);
    assert_eq!(e.kind, "failed");
    assert_eq!(e.message, "adb went away");
  }

  #[test]
  fn kinded_errors_keep_their_kind_and_map_status() {
    let e = ApiError::from_command(Kinded {
      kind: "notRunning",
      message: "Pixel is not running.",
    });
    assert_eq!(e.status, 409);
    assert_eq!(e.kind, "not_running");
    assert_eq!(e.message, "Pixel is not running.");

    assert_eq!(
      ApiError::from_command(Kinded {
        kind: "notFound",
        message: ""
      })
      .status,
      404
    );
    assert_eq!(
      ApiError::from_command(Kinded {
        kind: "timeout",
        message: ""
      })
      .status,
      504
    );
    assert_eq!(
      ApiError::from_command(Kinded {
        kind: "io",
        message: ""
      })
      .status,
      500
    );
  }

  #[test]
  fn the_error_body_has_kind_and_message() {
    let body = ApiError::not_found("No device named x.").to_json();
    assert_eq!(body["error"]["kind"], "not_found");
    assert_eq!(body["error"]["message"], "No device named x.");
  }
}
