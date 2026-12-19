//! SDK licence model and the `<sdk>/licenses/` acceptance files.
//!
//! Every one of the 311 `<remotePackage>` entries in `repository2-3.xml`
//! carries a `<uses-license ref="…"/>`, and the manifest defines the licence
//! bodies inline. Gradle and Android Studio refuse to use an SDK whose
//! `licenses/` directory does not record acceptance, so a self-contained SDK
//! that never writes those files is not actually usable by the tools people
//! point at it.
//!
//! # On-disk format (verified, not guessed)
//!
//! Checked on 2026-08-29 against a real Android Studio SDK at
//! `~/Library/Android/sdk/licenses/`:
//!
//! * one file per licence id, named exactly after the id
//!   (`licenses/android-sdk-license`), no extension;
//! * the content is a newline followed by the 40-character lowercase hex SHA-1
//!   of the licence text — 41 bytes, with **no** trailing newline;
//! * additional accepted revisions accumulate as further `\n<hash>` records, so
//!   the file is a list of accepted hashes each preceded by a newline.
//!
//! The hash covers the `<license>` element's text **exactly as parsed**: XML
//! entities resolved, no trimming, and the trailing newline before `</license>`
//! included. That was proven rather than assumed — the licence body embedded in
//! that SDK's installed `platform-tools/package.xml` hashes to
//! `24333f8a63b6825ea9c5514f83c2829b004d1fee`, which is precisely the hash
//! stored in its `licenses/android-sdk-license`.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

/// Directory under the SDK root holding acceptance records.
pub const LICENSES_DIR: &str = "licenses";

/// One licence body declared by a repository manifest.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct License {
  /// Manifest id, e.g. `android-sdk-license`. Also the acceptance file name.
  pub id: String,
  /// The `type` attribute; every licence Google ships is `text`.
  pub license_type: String,
  /// Full licence body, byte-for-byte as parsed from the manifest.
  pub text: String,
}

impl License {
  /// SHA-1 of the licence text, lowercase hex — the value written into the
  /// acceptance file and the value Gradle recomputes when it checks.
  pub fn hash(&self) -> String {
    sha1_hex(self.text.as_bytes())
  }
}

/// A licence plus its local acceptance state, for the UI.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct LicenseStatus {
  pub id: String,
  pub license_type: String,
  pub text: String,
  /// Hash that must appear in `licenses/<id>` for this body to count as
  /// accepted.
  pub hash: String,
  pub accepted: bool,
  /// Package paths in the manifest that reference this licence.
  pub packages: Vec<String>,
}

fn sha1_hex(bytes: &[u8]) -> String {
  use sha1::{Digest, Sha1};
  use std::fmt::Write;
  let mut hasher = Sha1::new();
  hasher.update(bytes);
  let digest = hasher.finalize();
  let mut out = String::with_capacity(digest.len() * 2);
  for byte in digest {
    let _ = write!(&mut out, "{byte:02x}");
  }
  out
}

/// Reject an id that could escape the `licenses/` directory. Manifest ids are
/// plain slugs; anything else is treated as hostile input.
fn validate_id(id: &str) -> Result<(), String> {
  if id.is_empty() {
    return Err("empty licence id".to_string());
  }
  let ok = id
    .bytes()
    .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_' || b == b'.');
  if !ok || id.starts_with('.') {
    return Err(format!("invalid licence id: {id}"));
  }
  Ok(())
}

/// Path of the acceptance file for `id`.
pub fn license_file_path(sdk_root: &Path, id: &str) -> Result<PathBuf, String> {
  validate_id(id)?;
  Ok(sdk_root.join(LICENSES_DIR).join(id))
}

/// Hashes already recorded in an acceptance file. Missing file means none.
pub fn accepted_hashes(sdk_root: &Path, id: &str) -> Result<Vec<String>, String> {
  let path = license_file_path(sdk_root, id)?;
  let contents = match fs::read_to_string(&path) {
    Ok(text) => text,
    Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
    Err(error) => return Err(format!("read {}: {error}", path.display())),
  };
  Ok(parse_acceptance_file(&contents))
}

/// Split an acceptance file into its recorded hashes.
///
/// Kept separate from the I/O so the exact format is directly testable: the
/// file is a sequence of `\n<hash>` records, so splitting on newlines and
/// dropping the empty leading field yields the hashes.
pub fn parse_acceptance_file(contents: &str) -> Vec<String> {
  contents
    .split('\n')
    .map(str::trim)
    .filter(|line| !line.is_empty())
    .map(str::to_ascii_lowercase)
    .collect()
}

/// Serialise a hash list back into the on-disk representation: each record
/// preceded by a newline, and no trailing newline.
pub fn render_acceptance_file(hashes: &[String]) -> String {
  let mut out = String::new();
  for hash in hashes {
    out.push('\n');
    out.push_str(hash);
  }
  out
}

/// True when `license`'s current body is already accepted under `sdk_root`.
pub fn is_accepted(sdk_root: &Path, license: &License) -> Result<bool, String> {
  let hash = license.hash();
  Ok(accepted_hashes(sdk_root, &license.id)?.contains(&hash))
}

/// Record acceptance of `license`. Idempotent: re-accepting an already
/// recorded body rewrites nothing. A previously accepted older revision of the
/// same licence is preserved, matching what the Android tooling does.
pub fn accept(sdk_root: &Path, license: &License) -> Result<(), String> {
  let path = license_file_path(sdk_root, &license.id)?;
  let hash = license.hash();
  let mut hashes = accepted_hashes(sdk_root, &license.id)?;
  if hashes.contains(&hash) {
    return Ok(());
  }
  hashes.push(hash);
  let parent = path
    .parent()
    .ok_or_else(|| format!("no parent for {}", path.display()))?;
  fs::create_dir_all(parent).map_err(|e| format!("mkdir {}: {e}", parent.display()))?;
  fs::write(&path, render_acceptance_file(&hashes))
    .map_err(|e| format!("write {}: {e}", path.display()))
}

/// Drop the acceptance record for `id` entirely.
pub fn revoke(sdk_root: &Path, id: &str) -> Result<(), String> {
  let path = license_file_path(sdk_root, id)?;
  match fs::remove_file(&path) {
    Ok(()) => Ok(()),
    Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
    Err(error) => Err(format!("remove {}: {error}", path.display())),
  }
}

/// Join parsed licences with their local acceptance state and the packages
/// that reference them.
///
/// `uses` maps a package path to the licence id it references.
pub fn statuses(
  sdk_root: &Path,
  licenses: &[License],
  uses: &BTreeMap<String, String>,
) -> Vec<LicenseStatus> {
  let mut out: Vec<LicenseStatus> = licenses
    .iter()
    .map(|license| {
      let mut packages: Vec<String> = uses
        .iter()
        .filter(|(_, id)| *id == &license.id)
        .map(|(path, _)| path.clone())
        .collect();
      packages.sort();
      LicenseStatus {
        id: license.id.clone(),
        license_type: license.license_type.clone(),
        text: license.text.clone(),
        hash: license.hash(),
        accepted: is_accepted(sdk_root, license).unwrap_or(false),
        packages,
      }
    })
    .collect();
  out.sort_by(|a, b| a.id.cmp(&b.id));
  out
}

#[cfg(test)]
mod tests {
  use super::*;
  use tempfile::TempDir;

  fn license(id: &str, text: &str) -> License {
    License {
      id: id.to_string(),
      license_type: "text".to_string(),
      text: text.to_string(),
    }
  }

  #[test]
  fn sha1_hex_matches_the_known_vector() {
    assert_eq!(sha1_hex(b"abc"), "a9993e364706816aba3e25717850c26c9cd0d89d");
    assert_eq!(sha1_hex(b""), "da39a3ee5e6b4b0d3255bfef95601890afd80709");
  }

  #[test]
  fn hash_is_over_the_untrimmed_text() {
    // The manifest body ends with a newline before </license>; that byte is
    // part of what the Android tooling hashes, so trimming would silently
    // produce a hash Gradle never accepts.
    let with_newline = license("android-sdk-license", "Terms\n");
    let trimmed = license("android-sdk-license", "Terms");
    assert_ne!(with_newline.hash(), trimmed.hash());
    assert_eq!(with_newline.hash(), sha1_hex(b"Terms\n"));
  }

  #[test]
  fn acceptance_file_is_newline_prefixed_with_no_trailing_newline() {
    // Byte-for-byte the shape observed in a real SDK: 41 bytes for one hash.
    let hash = "24333f8a63b6825ea9c5514f83c2829b004d1fee".to_string();
    let rendered = render_acceptance_file(std::slice::from_ref(&hash));
    assert_eq!(rendered, format!("\n{hash}"));
    assert_eq!(rendered.len(), 41);
    assert!(rendered.starts_with('\n'));
    assert!(!rendered.ends_with('\n'));
  }

  #[test]
  fn acceptance_file_round_trips_multiple_hashes() {
    let hashes = vec![
      "24333f8a63b6825ea9c5514f83c2829b004d1fee".to_string(),
      "84831b9409646a918e30573bab4c9c91346d8abd".to_string(),
    ];
    let rendered = render_acceptance_file(&hashes);
    assert_eq!(rendered.len(), 82);
    assert_eq!(parse_acceptance_file(&rendered), hashes);
  }

  #[test]
  fn parse_acceptance_file_tolerates_real_world_whitespace() {
    // A hand-edited or CRLF-mangled file must still be readable.
    let parsed = parse_acceptance_file("\nAAAA\r\n\n  bbbb  \n");
    assert_eq!(parsed, vec!["aaaa".to_string(), "bbbb".to_string()]);
    assert!(parse_acceptance_file("").is_empty());
    assert!(parse_acceptance_file("\n").is_empty());
  }

  #[test]
  fn accept_writes_the_expected_file() {
    let dir = TempDir::new().expect("tempdir");
    let lic = license("android-sdk-license", "Terms and Conditions\n");
    accept(dir.path(), &lic).expect("accept");

    let path = dir.path().join("licenses").join("android-sdk-license");
    let contents = fs::read_to_string(&path).expect("read");
    assert_eq!(contents, format!("\n{}", lic.hash()));
    assert!(is_accepted(dir.path(), &lic).expect("check"));
  }

  #[test]
  fn accept_is_idempotent() {
    let dir = TempDir::new().expect("tempdir");
    let lic = license("android-sdk-license", "Terms\n");
    accept(dir.path(), &lic).expect("accept");
    accept(dir.path(), &lic).expect("accept again");
    assert_eq!(accepted_hashes(dir.path(), &lic.id).expect("read").len(), 1);
  }

  #[test]
  fn accepting_a_new_revision_keeps_the_old_hash() {
    let dir = TempDir::new().expect("tempdir");
    let old = license("android-sdk-license", "Terms v1\n");
    let new = license("android-sdk-license", "Terms v2\n");
    accept(dir.path(), &old).expect("accept old");
    accept(dir.path(), &new).expect("accept new");

    let hashes = accepted_hashes(dir.path(), "android-sdk-license").expect("read");
    assert_eq!(hashes, vec![old.hash(), new.hash()]);
    assert!(is_accepted(dir.path(), &old).expect("old still accepted"));
    assert!(is_accepted(dir.path(), &new).expect("new accepted"));
  }

  #[test]
  fn unaccepted_license_reads_as_not_accepted() {
    let dir = TempDir::new().expect("tempdir");
    let lic = license("android-sdk-license", "Terms\n");
    assert!(!is_accepted(dir.path(), &lic).expect("check"));
    assert!(
      accepted_hashes(dir.path(), &lic.id)
        .expect("read")
        .is_empty()
    );
  }

  #[test]
  fn a_changed_body_invalidates_a_stale_acceptance() {
    let dir = TempDir::new().expect("tempdir");
    accept(dir.path(), &license("android-sdk-license", "Terms v1\n")).expect("accept");
    let updated = license("android-sdk-license", "Terms v2\n");
    assert!(!is_accepted(dir.path(), &updated).expect("check"));
  }

  #[test]
  fn revoke_removes_the_record_and_is_idempotent() {
    let dir = TempDir::new().expect("tempdir");
    let lic = license("android-sdk-license", "Terms\n");
    accept(dir.path(), &lic).expect("accept");
    revoke(dir.path(), &lic.id).expect("revoke");
    assert!(!is_accepted(dir.path(), &lic).expect("check"));
    revoke(dir.path(), &lic.id).expect("revoke again");
  }

  #[test]
  fn license_id_cannot_escape_the_licenses_directory() {
    let dir = TempDir::new().expect("tempdir");
    for hostile in ["../escape", "a/b", "..", ".hidden", "", "a\\b"] {
      assert!(
        license_file_path(dir.path(), hostile).is_err(),
        "{hostile} should be rejected"
      );
    }
    assert!(license_file_path(dir.path(), "android-sdk-license").is_ok());
    assert!(license_file_path(dir.path(), "android-sdk-preview-license").is_ok());
  }

  fn uses_map() -> BTreeMap<String, String> {
    BTreeMap::from([
      (
        "platform-tools".to_string(),
        "android-sdk-license".to_string(),
      ),
      ("emulator".to_string(), "android-sdk-license".to_string()),
      (
        "system-images;android-CANARY;google_apis;arm64-v8a".to_string(),
        "android-sdk-preview-license".to_string(),
      ),
    ])
  }

  #[test]
  fn statuses_group_packages_under_their_license() {
    let dir = TempDir::new().expect("tempdir");
    let licenses = vec![
      license("android-sdk-license", "Terms\n"),
      license("android-sdk-preview-license", "Preview terms\n"),
    ];
    accept(dir.path(), &licenses[0]).expect("accept");

    let statuses = statuses(dir.path(), &licenses, &uses_map());
    assert_eq!(statuses.len(), 2);
    assert_eq!(statuses[0].id, "android-sdk-license");
    assert!(statuses[0].accepted);
    assert_eq!(statuses[0].packages, vec!["emulator", "platform-tools"]);
    assert_eq!(statuses[1].id, "android-sdk-preview-license");
    assert!(!statuses[1].accepted);
    assert_eq!(statuses[1].packages.len(), 1);
  }

  #[test]
  fn statuses_carry_the_hash_a_caller_must_match() {
    // The UI decides clearance from these rows: a package is cleared when the
    // status covering it is accepted. Nothing else needs to recompute it.
    let dir = TempDir::new().expect("tempdir");
    let licenses = vec![license("android-sdk-license", "Terms\n")];
    let rows = statuses(dir.path(), &licenses, &uses_map());
    assert_eq!(rows[0].hash, licenses[0].hash());
    assert!(!rows[0].accepted);
    assert!(rows[0].packages.contains(&"emulator".to_string()));

    accept(dir.path(), &licenses[0]).expect("accept");
    assert!(statuses(dir.path(), &licenses, &uses_map())[0].accepted);
  }

  #[test]
  fn a_reference_to_an_undeclared_license_produces_no_row() {
    // The manifest is the source of truth; if it references an id it never
    // defines, there is nothing to present and nothing to accept.
    let dir = TempDir::new().expect("tempdir");
    let uses = BTreeMap::from([("emulator".to_string(), "ghost-license".to_string())]);
    assert!(statuses(dir.path(), &[], &uses).is_empty());
  }
}
