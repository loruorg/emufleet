//! Locating and reading the emulator console authentication token.
//!
//! The emulator writes a token to `~/.emulator_console_auth_token` and refuses
//! every verb until a client sends `auth <token>`. Its own error strings, taken
//! verbatim from the shipped `qemu-system-aarch64` (emulator 36.2.12.0), are:
//!
//! ```text
//! KO: missing authentication token
//! KO: unable to read ~/.emulator_console_auth_token
//! KO: authentication token does not match ~/.emulator_console_auth_token
//! ```
//!
//! **This module never decides whether auth is required.** That is read off the
//! banner in [`crate::console::client`], because the banner is the emulator's
//! own statement of its policy and cannot go stale. Guessing the policy from
//! the token file is where this would break: the widely-repeated claim that an
//! *empty* token file disables authentication is **unverified here** — no
//! emulator was running on this machine to confirm it, and the string table
//! does not encode the branch. So the file is only ever a source of a token,
//! never a source of policy, and an empty file is treated exactly like a
//! missing one: no token, fall back to `adb emu`.

use std::path::{Path, PathBuf};

/// The file the emulator writes its console token into, in its `HOME`.
pub const TOKEN_FILE_NAME: &str = ".emulator_console_auth_token";

/// Where the token lives, or `None` when no home directory is knowable.
///
/// On Unix every emulator EmuFleet starts gets the managed tool home as `HOME`
/// (see `runtime::proc::ManagedEnv`), so that is where its token is. The real
/// home is the fallback, for an emulator an older build started and this one
/// adopted, and for Windows, where `HOME` is not what the emulator reads.
pub fn token_path() -> Option<PathBuf> {
  let managed = cfg!(unix).then(|| crate::paths::tool_home_dir().join(TOKEN_FILE_NAME));
  let real = dirs::home_dir().map(|home| home.join(TOKEN_FILE_NAME));
  pick_token_path(managed, real)
}

/// The first candidate that exists, else the first candidate at all. Pure
/// apart from the existence check, so the order is testable.
fn pick_token_path(managed: Option<PathBuf>, real: Option<PathBuf>) -> Option<PathBuf> {
  let candidates: Vec<PathBuf> = managed.into_iter().chain(real).collect();
  candidates
    .iter()
    .find(|path| path.is_file())
    .or_else(|| candidates.first())
    .cloned()
}

/// What the token file had to offer.
///
/// Every non-`Present` case means the same thing to a caller: this process
/// cannot satisfy an `auth` challenge, so a console that demands one has to be
/// reached through `adb emu` instead. They are kept apart only so the failure
/// shown to a user names the actual cause.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TokenState {
  /// A usable token. Never empty, never contains whitespace.
  Present(String),
  /// The file exists but holds nothing but whitespace.
  Empty,
  /// No such file. Normal before the first emulator of the session starts.
  Missing,
  /// The file is there but could not be read (permissions, a directory, IO).
  Unreadable(String),
}

impl TokenState {
  /// The token, when there is one to send.
  pub fn token(&self) -> Option<&str> {
    match self {
      Self::Present(token) => Some(token),
      _ => None,
    }
  }

  /// Why an `auth` challenge cannot be answered, for a message a user can act
  /// on. `None` when it can be.
  pub fn blocker(&self) -> Option<String> {
    let path = token_path()
      .map(|p| p.display().to_string())
      .unwrap_or_else(|| format!("~/{TOKEN_FILE_NAME}"));
    match self {
      Self::Present(_) => None,
      Self::Empty => Some(format!("{path} is empty")),
      Self::Missing => Some(format!("{path} does not exist")),
      Self::Unreadable(why) => Some(format!("{path} could not be read: {why}")),
    }
  }
}

/// Turn the raw bytes of the token file into a state. Pure, so the whitespace
/// and empty-file rules are testable without touching a filesystem.
///
/// The emulator compares the token against the file's contents with the
/// trailing newline stripped, so trimming here is required, not cosmetic. A
/// token containing interior whitespace would be split by the console's own
/// argument parser and could never match, so it is rejected as unusable rather
/// than sent and refused.
pub fn classify(raw: &str) -> TokenState {
  let trimmed = raw.trim();
  if trimmed.is_empty() {
    return TokenState::Empty;
  }
  if trimmed.chars().any(char::is_whitespace) {
    return TokenState::Unreadable("token contains whitespace".to_string());
  }
  if trimmed.chars().any(|c| c.is_control()) {
    return TokenState::Unreadable("token contains control characters".to_string());
  }
  TokenState::Present(trimmed.to_string())
}

/// Read and classify the token at an explicit path. Split from [`read_token`]
/// so tests can point it at a temporary directory.
pub fn read_token_at(path: &Path) -> TokenState {
  match std::fs::read_to_string(path) {
    Ok(raw) => classify(&raw),
    Err(error) if error.kind() == std::io::ErrorKind::NotFound => TokenState::Missing,
    Err(error) => TokenState::Unreadable(error.to_string()),
  }
}

/// Read and classify `~/.emulator_console_auth_token`.
pub fn read_token() -> TokenState {
  match token_path() {
    Some(path) => read_token_at(&path),
    None => TokenState::Unreadable("no home directory".to_string()),
  }
}

#[cfg(test)]
mod tests {
  use super::{TokenState, classify, pick_token_path, read_token_at};

  #[test]
  fn the_managed_token_wins_and_the_real_home_is_only_a_fallback() {
    let dir = tempfile::tempdir().expect("tempdir");
    let managed = dir.path().join("managed/.emulator_console_auth_token");
    let real = dir.path().join("real/.emulator_console_auth_token");

    // Neither exists yet: the managed path is where the next emulator writes.
    assert_eq!(
      pick_token_path(Some(managed.clone()), Some(real.clone())),
      Some(managed.clone())
    );

    // Only an older emulator's token in the real home exists.
    std::fs::create_dir_all(real.parent().expect("parent")).expect("mkdir");
    std::fs::write(&real, "abc").expect("write");
    assert_eq!(
      pick_token_path(Some(managed.clone()), Some(real.clone())),
      Some(real.clone())
    );

    // Once the managed one exists it wins.
    std::fs::create_dir_all(managed.parent().expect("parent")).expect("mkdir");
    std::fs::write(&managed, "def").expect("write");
    assert_eq!(
      pick_token_path(Some(managed.clone()), Some(real)),
      Some(managed)
    );
    assert_eq!(pick_token_path(None, None), None);
  }

  #[test]
  fn a_plain_token_is_present() {
    assert_eq!(
      classify("Ej3kQ1nZm2pLxR7t"),
      TokenState::Present("Ej3kQ1nZm2pLxR7t".to_string())
    );
  }

  #[test]
  fn the_trailing_newline_is_stripped() {
    // The emulator strips it too; leaving it on guarantees a mismatch.
    assert_eq!(
      classify("Ej3kQ1nZm2pLxR7t\n"),
      TokenState::Present("Ej3kQ1nZm2pLxR7t".to_string())
    );
    assert_eq!(
      classify("  Ej3kQ1nZm2pLxR7t  \r\n"),
      TokenState::Present("Ej3kQ1nZm2pLxR7t".to_string())
    );
  }

  #[test]
  fn an_empty_or_blank_file_is_empty_not_a_token() {
    assert_eq!(classify(""), TokenState::Empty);
    assert_eq!(classify("   \n\t \r\n"), TokenState::Empty);
  }

  #[test]
  fn interior_whitespace_makes_a_token_unusable() {
    // The console splits its arguments on whitespace, so such a token could
    // never match. Refusing it here is what routes the caller to `adb emu`
    // instead of sending something guaranteed to be answered with a KO.
    assert!(matches!(classify("two words"), TokenState::Unreadable(_)));
  }

  #[test]
  fn a_control_character_makes_a_token_unusable() {
    assert!(matches!(classify("tok\u{7}en"), TokenState::Unreadable(_)));
  }

  #[test]
  fn a_missing_file_is_missing_not_an_error() {
    let dir = tempfile::tempdir().expect("tempdir");
    assert_eq!(read_token_at(&dir.path().join("nope")), TokenState::Missing);
  }

  #[test]
  fn a_real_file_round_trips() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join(".emulator_console_auth_token");
    std::fs::write(&path, "abc123XYZ\n").expect("write");
    assert_eq!(
      read_token_at(&path),
      TokenState::Present("abc123XYZ".to_string())
    );
  }

  #[test]
  fn a_directory_where_the_token_should_be_is_unreadable() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("token-dir");
    std::fs::create_dir(&path).expect("mkdir");
    assert!(matches!(read_token_at(&path), TokenState::Unreadable(_)));
  }

  #[test]
  fn only_a_present_token_clears_the_blocker() {
    assert!(TokenState::Present("t".into()).blocker().is_none());
    assert!(TokenState::Empty.blocker().is_some());
    assert!(TokenState::Missing.blocker().is_some());
    assert!(TokenState::Unreadable("io".into()).blocker().is_some());
  }

  #[test]
  fn token_is_exposed_only_when_present() {
    assert_eq!(TokenState::Present("t".into()).token(), Some("t"));
    assert_eq!(TokenState::Empty.token(), None);
    assert_eq!(TokenState::Missing.token(), None);
  }
}
