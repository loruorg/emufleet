//! The bearer token and the request-origin checks.
//!
//! The token is 256 random bits, hex encoded, kept in one file in the data root
//! with owner-only permissions. The server reads it from memory on every
//! request, so a rotation takes effect at once and needs no restart.
//!
//! Host and Origin are checked before the token. A web page can make a browser
//! send requests to 127.0.0.1, and with DNS rebinding it can make them look
//! same-origin. Neither trick can produce `Host: 127.0.0.1:<port>` together
//! with a matching or absent `Origin`.

use sha2::{Digest, Sha256};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::RwLock;

/// 256 bits.
pub const TOKEN_BYTES: usize = 32;

/// A fresh random token: 64 lowercase hex characters.
pub fn generate_token() -> Result<String, String> {
  let mut bytes = [0u8; TOKEN_BYTES];
  getrandom::fill(&mut bytes).map_err(|e| format!("Could not read random bytes: {e}"))?;
  Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
}

/// The token in `path`, or `None` when the file is absent or empty.
pub fn read_token(path: &Path) -> Option<String> {
  let text = fs::read_to_string(path).ok()?;
  let token = text.trim();
  (!token.is_empty()).then(|| token.to_string())
}

/// Write `token` to `path` with mode 0600 on unix. The file is written beside
/// the target and renamed over it, so a reader never sees half a token.
pub fn write_token(path: &Path, token: &str) -> Result<(), String> {
  let fail = |e: std::io::Error| format!("Could not write {}: {e}", path.display());
  if let Some(dir) = path.parent() {
    fs::create_dir_all(dir).map_err(fail)?;
  }
  let tmp = path.with_extension("tmp");
  let _ = fs::remove_file(&tmp);
  let mut options = fs::OpenOptions::new();
  options.write(true).create_new(true);
  #[cfg(unix)]
  {
    use std::os::unix::fs::OpenOptionsExt;
    options.mode(0o600);
  }
  let mut file = options.open(&tmp).map_err(fail)?;
  file.write_all(token.as_bytes()).map_err(fail)?;
  file.sync_all().map_err(fail)?;
  drop(file);
  fs::rename(&tmp, path).map_err(fail)
}

/// Compare two byte strings in time that depends only on their length.
pub fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
  if a.len() != b.len() {
    return false;
  }
  let diff = a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y));
  std::hint::black_box(diff) == 0
}

/// Whether `presented` is the token. Both sides are hashed first, so the
/// comparison does not even leak the token's length.
pub fn token_matches(presented: &str, expected: &str) -> bool {
  let a = Sha256::digest(presented.as_bytes());
  let b = Sha256::digest(expected.as_bytes());
  constant_time_eq(&a[..], &b[..])
}

/// Proof that a server holds `token`, for `nonce`. The stdio bridge asks for
/// it before it sends the token, so a program that took the port while the
/// app is off never gets the token.
pub fn proof(token: &str, nonce: &str) -> String {
  let mut hash = Sha256::new();
  hash.update(b"emufleet-proof\0");
  hash.update(nonce.as_bytes());
  hash.update(b"\0");
  hash.update(token.as_bytes());
  hash.finalize().iter().map(|b| format!("{b:02x}")).collect()
}

/// A nonce for [`proof`]: 32 to 128 lowercase hex characters.
pub fn valid_nonce(nonce: &str) -> bool {
  (32..=128).contains(&nonce.len())
    && nonce
      .bytes()
      .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// The token from an `Authorization: Bearer <token>` header value.
pub fn bearer(header: &str) -> Option<&str> {
  let (scheme, token) = header.trim().split_once(' ')?;
  scheme
    .eq_ignore_ascii_case("bearer")
    .then(|| token.trim())
    .filter(|t| !t.is_empty())
}

/// Only `127.0.0.1:<port>` and `localhost:<port>` may name this server.
pub fn host_allowed(host: Option<&str>, port: u16) -> bool {
  let Some(host) = host else {
    return false;
  };
  let host = host.trim().to_ascii_lowercase();
  host == format!("127.0.0.1:{port}") || host == format!("localhost:{port}")
}

/// No `Origin` (a non-browser client), or exactly this server's own origin.
pub fn origin_allowed(origin: Option<&str>, port: u16) -> bool {
  match origin {
    None => true,
    Some(origin) => {
      origin == format!("http://127.0.0.1:{port}") || origin == format!("http://localhost:{port}")
    }
  }
}

/// The token file and the copy of it in memory.
pub struct TokenStore {
  path: PathBuf,
  current: RwLock<Option<String>>,
}

impl TokenStore {
  /// Reads the file now. Creates nothing.
  pub fn open(path: PathBuf) -> Self {
    let current = read_token(&path);
    Self {
      path,
      current: RwLock::new(current),
    }
  }

  /// The current token, if one exists.
  pub fn get(&self) -> Option<String> {
    self.current.read().ok().and_then(|t| t.clone())
  }

  pub fn present(&self) -> bool {
    self.get().is_some()
  }

  /// The current token, creating and storing one on first use.
  pub fn get_or_create(&self) -> Result<String, String> {
    if let Some(token) = self.get() {
      return Ok(token);
    }
    self.rotate()
  }

  /// Replace the token. Every client holding the old one is refused from now.
  pub fn rotate(&self) -> Result<String, String> {
    let token = generate_token()?;
    write_token(&self.path, &token)?;
    if let Ok(mut current) = self.current.write() {
      *current = Some(token.clone());
    }
    Ok(token)
  }

  /// Whether `presented` is the current token. False when there is none.
  pub fn verify(&self, presented: &str) -> bool {
    self
      .get()
      .is_some_and(|expected| token_matches(presented, &expected))
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn tokens_are_256_bit_hex_and_differ() {
    let a = generate_token().expect("token");
    let b = generate_token().expect("token");
    assert_eq!(a.len(), TOKEN_BYTES * 2);
    assert!(a.chars().all(|c| c.is_ascii_hexdigit()));
    assert_ne!(a, b);
  }

  #[test]
  fn constant_time_eq_compares_content_and_length() {
    assert!(constant_time_eq(b"abc", b"abc"));
    assert!(!constant_time_eq(b"abc", b"abx"));
    assert!(!constant_time_eq(b"abc", b"abcd"));
    assert!(constant_time_eq(b"", b""));
  }

  #[test]
  fn token_matches_only_the_exact_token() {
    assert!(token_matches("secret", "secret"));
    assert!(!token_matches("secret ", "secret"));
    assert!(!token_matches("Secret", "secret"));
    assert!(!token_matches("", "secret"));
  }

  #[test]
  fn bearer_parses_the_scheme_case_insensitively() {
    assert_eq!(bearer("Bearer abc"), Some("abc"));
    assert_eq!(bearer("bearer  abc "), Some("abc"));
    assert_eq!(bearer("Basic abc"), None);
    assert_eq!(bearer("Bearer"), None);
    assert_eq!(bearer("Bearer "), None);
  }

  #[test]
  fn only_loopback_hosts_on_our_port_pass() {
    assert!(host_allowed(Some("127.0.0.1:47321"), 47321));
    assert!(host_allowed(Some("localhost:47321"), 47321));
    assert!(host_allowed(Some("LOCALHOST:47321"), 47321));
    assert!(!host_allowed(Some("127.0.0.1:47322"), 47321));
    assert!(!host_allowed(Some("127.0.0.1"), 47321));
    assert!(!host_allowed(Some("evil.example:47321"), 47321));
    assert!(!host_allowed(Some("0.0.0.0:47321"), 47321));
    assert!(!host_allowed(None, 47321));
  }

  #[test]
  fn only_our_own_origin_or_none_passes() {
    assert!(origin_allowed(None, 47321));
    assert!(origin_allowed(Some("http://127.0.0.1:47321"), 47321));
    assert!(origin_allowed(Some("http://localhost:47321"), 47321));
    assert!(!origin_allowed(Some("http://localhost:3000"), 47321));
    assert!(!origin_allowed(Some("https://127.0.0.1:47321"), 47321));
    assert!(!origin_allowed(Some("http://evil.example"), 47321));
    assert!(!origin_allowed(Some("null"), 47321));
  }

  #[test]
  fn the_store_creates_rotates_and_verifies() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("api-token");
    let store = TokenStore::open(path.clone());
    assert!(!store.present());
    assert!(!store.verify(""), "no token means nothing verifies");

    let first = store.get_or_create().expect("create");
    assert_eq!(store.get_or_create().expect("again"), first, "created once");
    assert_eq!(read_token(&path).as_deref(), Some(first.as_str()));
    assert!(store.verify(&first));

    let second = store.rotate().expect("rotate");
    assert_ne!(first, second);
    assert!(!store.verify(&first), "the old token is refused at once");
    assert!(store.verify(&second));
    assert_eq!(TokenStore::open(path).get(), Some(second));
  }

  #[cfg(unix)]
  #[test]
  fn the_token_file_is_owner_only() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("api-token");
    write_token(&path, "x").expect("write");
    let mode = fs::metadata(&path).expect("stat").permissions().mode();
    assert_eq!(mode & 0o777, 0o600);
  }
}
