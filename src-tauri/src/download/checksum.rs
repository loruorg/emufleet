//! The SHA-256 of a file on the disk.

use sha2::{Digest, Sha256};
use std::fmt::Write;
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};

fn sha256(path: &Path) -> Result<String, String> {
  let mut file = File::open(path).map_err(|e| format!("open {}: {e}", path.display()))?;
  let mut hasher = Sha256::new();
  let mut buffer = [0u8; 64 * 1024];
  loop {
    let read = file.read(&mut buffer).map_err(|e| format!("read: {e}"))?;
    if read == 0 {
      break;
    }
    hasher.update(&buffer[..read]);
  }
  let mut hex = String::with_capacity(64);
  for byte in hasher.finalize() {
    let _ = write!(hex, "{byte:02x}");
  }
  Ok(hex)
}

/// Refuse a file with another SHA-256 than `expected`. It runs away from the
/// async threads, because a large file takes seconds.
pub async fn verify(path: PathBuf, expected: String) -> Result<(), String> {
  let actual = tokio::task::spawn_blocking(move || sha256(&path))
    .await
    .map_err(|e| format!("verify task: {e}"))??;
  if actual.eq_ignore_ascii_case(&expected) {
    return Ok(());
  }
  Err(format!(
    "checksum mismatch: expected {expected}, got {actual}"
  ))
}

#[cfg(test)]
mod tests {
  use super::verify;

  const ABC: &str = "BA7816BF8F01CFEA414140DE5DAE2223B00361A396177A9CB410FF61F20015AD";

  #[tokio::test]
  async fn only_the_file_with_this_checksum_passes() {
    let folder = tempfile::tempdir().expect("folder");
    let path = folder.path().join("a");
    std::fs::write(&path, "abc").expect("write");
    verify(path.clone(), ABC.into()).await.expect("the same");
    std::fs::write(&path, "abd").expect("write");
    let error = verify(path, ABC.into()).await.expect_err("another");
    assert!(error.contains("mismatch"), "{error}");
  }
}
