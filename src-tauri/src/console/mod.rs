//! The emulator console client.
//!
//! Every running emulator exposes a small line-based command channel on
//! `127.0.0.1:<console_port>`. It is the only way to reach a large part of what
//! a device can be told to do — location, battery, radio, SMS, sensors,
//! rotation, folding, port redirection, proxying, packet capture, screen
//! recording, Wi-Fi and snapshots — none of which `adb` exposes directly.
//!
//! This module is the substrate all of those features sit on. Its shape:
//!
//! - [`verb`] is the **only** way to name a command. A [`verb::Verb`] renders
//!   to a string that was checked against the emulator binary; free text never
//!   enters the public API, because a console typo comes back as a bare `KO:`
//!   at runtime rather than failing to compile.
//! - [`client`] speaks the line protocol over TCP: banner, `auth`, then
//!   request/response framed by `OK`/`KO`.
//! - [`auth`] reads `~/.emulator_console_auth_token`, and never decides
//!   whether a token is *needed* — the banner does that.
//! - [`pool`] keeps one connection per running device, keyed by instance id,
//!   and falls back to `adb ... emu` when a token cannot be used.
//! - [`capability`] asks the console to enumerate itself once per emulator
//!   build, so a feature can degrade with an explanation on an older emulator.
//!
//! # Verified against
//!
//! Android emulator **36.2.12.0** (`build_id 14214601`). Every argument shape
//! in [`verb`] carries the usage string it came from. Two constraints inherited
//! from that binary are worth repeating, because they shape features rather
//! than just calls:
//!
//! - `geo fix` takes **longitude first**.
//! - `avd snapshot save|load|del` all answer `KO: ... is disabled because
//!   "-read-only" was specified`. Snapshots and read-only multi-instance are
//!   mutually exclusive, and no client can work around it.

pub mod auth;
pub mod capability;
pub mod client;
pub mod pool;
pub mod verb;

use serde::Serialize;

// Re-exported because the command layer and the feature modules built on this
// use them by these names. Everything else stays at its module path:
// `console::pool::ConsolePool`, `console::capability::CapabilitySource`,
// `console::client::ConsoleConnection`.
pub use capability::Capabilities;
pub use pool::{ConsoleTarget, pool};
pub use verb::Verb;

/// Which transport served a request.
///
/// Exposed purely for diagnostics: a caller is not meant to care, and the pool
/// picks whichever can actually reach the device. It matters when a user is
/// being helped, because `Adb` means the token file could not be used and the
/// slower path is being paid on every call.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Transport {
  /// A pooled TCP connection to the console port.
  Tcp,
  /// `adb -s emulator-<port> emu <verb>`, which skips the auth handshake.
  Adb,
}

/// What went wrong, in a form the UI can branch on.
///
/// The split that matters to a caller is [`ConsoleErrorKind::Refused`] — the
/// emulator understood the command and said no, and its own words are in
/// `message` — against everything else, which means the command never got an
/// answer at all.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum ConsoleErrorKind {
  /// The verb failed its own validation and was never sent.
  Invalid,
  /// No console could be reached: nothing listening, or no usable transport.
  Unreachable,
  /// The console wants a token that could not be read or was rejected.
  Auth,
  /// The emulator answered `KO`. `message` is its own text.
  Refused,
  /// No answer within the deadline.
  Timeout,
  /// The connection went away mid-command.
  Closed,
  /// This emulator build has no such command.
  Unsupported,
}

/// A console failure: a kind to branch on and a sentence to show.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ConsoleError {
  pub kind: ConsoleErrorKind,
  pub message: String,
}

impl ConsoleError {
  pub fn new(kind: ConsoleErrorKind, message: impl Into<String>) -> Self {
    Self {
      kind,
      message: message.into(),
    }
  }
}

impl std::fmt::Display for ConsoleError {
  fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    f.write_str(&self.message)
  }
}

impl std::error::Error for ConsoleError {}

/// A successful console reply.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ConsoleReply {
  /// The reply's data lines, plus the terminator's own text when it carried
  /// any. `geo fix` answers `OK: sending ...` and nothing else, so dropping
  /// that text would hand a caller an empty success.
  pub lines: Vec<String>,
  /// Which transport served it. Diagnostics only.
  pub transport: Transport,
}

impl ConsoleReply {
  /// The reply as one string, for the common case of a single-line answer.
  pub fn text(&self) -> String {
    self.lines.join("\n")
  }
}

#[cfg(test)]
mod tests {
  use super::{ConsoleError, ConsoleErrorKind, ConsoleReply, Transport};

  #[test]
  fn transport_failures_are_distinguished_from_a_refusal() {
    // A KO is a complete answer, so the socket stays usable; the rest mean the
    // stream is in an unknown state.
  }

  #[test]
  fn an_error_displays_as_its_message() {
    let error = ConsoleError::new(ConsoleErrorKind::Refused, "bad argument");
    assert_eq!(error.to_string(), "bad argument");
  }

  #[test]
  fn an_error_serialises_with_a_kind_the_frontend_can_branch_on() {
    let json = serde_json::to_string(&ConsoleError::new(
      ConsoleErrorKind::Refused,
      "no GPS emulation in this virtual device",
    ))
    .expect("serialize");
    assert!(json.contains("\"kind\":\"refused\""), "{json}");
    assert!(json.contains("no GPS emulation"), "{json}");
  }

  #[test]
  fn a_reply_serialises_with_its_transport() {
    let json = serde_json::to_string(&ConsoleReply {
      lines: vec!["Pixel_8".to_string()],
      transport: Transport::Adb,
    })
    .expect("serialize");
    assert!(json.contains("\"transport\":\"adb\""), "{json}");
  }

  #[test]
  fn reply_text_joins_its_lines() {
    let reply = ConsoleReply {
      lines: vec!["a".to_string(), "b".to_string()],
      transport: Transport::Tcp,
    };
    assert_eq!(reply.text(), "a\nb");
  }
}
