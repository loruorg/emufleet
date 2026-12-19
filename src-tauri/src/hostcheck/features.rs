//! `<sdk>/emulator/lib/advancedFeatures.ini`, read at runtime.
//!
//! NOTHING in this module hardcodes a feature default, and that is the whole
//! point. The file ships with the emulator package and its values move between
//! revisions, so any constant written into Rust is a latent lie. Two concrete
//! examples of that going wrong, both checked against the shipped file on this
//! machine (emulator Pkg.Revision 36.2.12):
//!
//! * `WiFiPacketStream` was assumed to be `off` by one reader and `on` by
//!   another. The shipped file line 477 actually reads `WiFiPacketStream = off`
//!   *on this revision*. Neither assumption is safe to carry in code; the file
//!   is the answer.
//! * `DownloadableSnapshot = on` (line 427) is why resizing userdata is hard:
//!   with it on, `userdata-qemu.img` is a QCOW2 rather than a raw ext4 image,
//!   so a naive `resize2fs`-style path does not apply. Other subsystems query
//!   this through [`EmulatorFeatures::is_on`] instead of guessing.
//!
//! Accordingly [`EmulatorFeatures::is_on`] returns `Option<bool>`: `None`
//! means "this file does not mention the flag", never "off".
//!
//! Format, verified by reading the shipped file: a flat list of
//! `Key = value` lines with `#` comment lines and no `[section]` headers
//! (101 key/value pairs across 551 lines).

use serde::Serialize;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// The feature flags the local emulator ships with, plus where they came from.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct EmulatorFeatures {
  /// Absolute path the flags were read from, when a read was attempted.
  pub source_path: Option<String>,
  /// True only when the file was found, read and parsed.
  pub loaded: bool,
  /// Every `Key = value` pair, verbatim, in name order.
  pub flags: BTreeMap<String, String>,
  /// Why loading failed, when it did.
  pub error: Option<String>,
}

impl EmulatorFeatures {
  /// The raw value of a flag, exactly as written in the file.
  pub fn get(&self, name: &str) -> Option<&str> {
    self.flags.get(name).map(String::as_str)
  }

  /// Whether a flag is enabled.
  ///
  /// `None` when the flag is absent from the file or carries a value that is
  /// not a recognised boolean. Callers must decide what to do about that;
  /// this function will not invent a default.
  pub fn is_on(&self, name: &str) -> Option<bool> {
    let value = self.get(name)?.trim();
    if value.eq_ignore_ascii_case("on") || value.eq_ignore_ascii_case("true") || value == "1" {
      Some(true)
    } else if value.eq_ignore_ascii_case("off")
      || value.eq_ignore_ascii_case("false")
      || value == "0"
    {
      Some(false)
    } else {
      None
    }
  }

  /// Whether `userdata-qemu.img` will be a QCOW2 image rather than a raw one.
  ///
  /// Driven by `DownloadableSnapshot`, read from the file. `None` when the
  /// flag is absent, which a disk-resize path must treat as "unknown", not as
  /// permission to proceed.
  pub fn userdata_is_qcow2(&self) -> Option<bool> {
    self.is_on("DownloadableSnapshot")
  }
}

/// Where the shipped feature file lives inside an SDK.
pub fn advanced_features_path(sdk_root: &Path) -> PathBuf {
  sdk_root
    .join("emulator")
    .join("lib")
    .join("advancedFeatures.ini")
}

/// Parse the flat `Key = value` body of `advancedFeatures.ini`.
///
/// Comment lines (`#` or `;`) and `[section]` headers are skipped; the file
/// observed here has no sections, but skipping them costs nothing and stops a
/// future sectioned file from producing junk keys. A later duplicate of a key
/// wins, matching last-write-wins ini semantics.
pub fn parse_advanced_features(text: &str) -> BTreeMap<String, String> {
  let mut flags = BTreeMap::new();
  for raw in text.lines() {
    let line = raw.trim();
    if line.is_empty() || line.starts_with('#') || line.starts_with(';') || line.starts_with('[') {
      continue;
    }
    let Some((key, value)) = line.split_once('=') else {
      continue;
    };
    let key = key.trim();
    if key.is_empty() || key.contains(char::is_whitespace) {
      continue;
    }
    flags.insert(key.to_string(), value.trim().to_string());
  }
  flags
}

/// Read and parse the feature file for an SDK. Never fails hard: an
/// unreadable file yields `loaded: false` with the reason attached, so the UI
/// can say "unknown" rather than showing invented defaults.
pub fn load(sdk_root: &Path) -> EmulatorFeatures {
  let path = advanced_features_path(sdk_root);
  let source_path = Some(path.to_string_lossy().to_string());
  match std::fs::read_to_string(&path) {
    Ok(text) => EmulatorFeatures {
      source_path,
      loaded: true,
      flags: parse_advanced_features(&text),
      error: None,
    },
    Err(e) => EmulatorFeatures {
      source_path,
      loaded: false,
      flags: BTreeMap::new(),
      error: Some(format!("could not read {}: {e}", path.display())),
    },
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  /// A trimmed but byte-faithful excerpt of the shipped
  /// `advancedFeatures.ini` on this machine, keeping the comment style and
  /// the exact spacing around `=`.
  const REAL_EXCERPT: &str = "\
#-------------------------------------------------------------------------------
# Advanced emulator features
#-------------------------------------------------------------------------------

# GLPipeChecksum----------------------------------------------------------------
# For every GL call that transfers between host and guest, GLPipeChecksum = on
# will compute a checksum consisting of some function of the actual bit vector
GLPipeChecksum = on
# ------------------------------------------------------------------------------
GrallocSync = off
GLDirectMem = off
GLESDynamicVersion = off
Vulkan = off
VirtioWifi = on
Minigbm = on
DownloadableSnapshot = on
WiFiPacketStream = off
";

  fn parsed() -> EmulatorFeatures {
    EmulatorFeatures {
      source_path: None,
      loaded: true,
      flags: parse_advanced_features(REAL_EXCERPT),
      error: None,
    }
  }

  #[test]
  fn comment_lines_never_become_flags() {
    // The comment "# For every GL call ... GLPipeChecksum = on" contains a
    // real-looking assignment and must not be parsed as one. The single
    // uncommented GLPipeChecksum line is the only source of its value.
    let flags = parse_advanced_features(REAL_EXCERPT);
    assert_eq!(flags.get("GLPipeChecksum").map(String::as_str), Some("on"));
    assert!(!flags.keys().any(|k| k.starts_with('#')));
    assert!(!flags.keys().any(|k| k.contains(' ')));
  }

  #[test]
  fn reads_the_real_shipped_values_verbatim() {
    let f = parsed();
    assert_eq!(f.get("GrallocSync"), Some("off"));
    assert_eq!(f.get("Vulkan"), Some("off"));
    assert_eq!(f.get("VirtioWifi"), Some("on"));
    assert_eq!(f.get("Minigbm"), Some("on"));
  }

  #[test]
  fn wifi_packet_stream_comes_from_the_file_not_a_constant() {
    // Guards the exact bug this module exists to prevent: the value is
    // whatever the file says, and a different file gives a different answer.
    let f = parsed();
    assert_eq!(f.is_on("WiFiPacketStream"), Some(false));

    let other = EmulatorFeatures {
      flags: parse_advanced_features("WiFiPacketStream = on\n"),
      loaded: true,
      ..EmulatorFeatures::default()
    };
    assert_eq!(other.is_on("WiFiPacketStream"), Some(true));
  }

  #[test]
  fn downloadable_snapshot_drives_the_qcow2_answer() {
    assert_eq!(parsed().userdata_is_qcow2(), Some(true));

    let off = EmulatorFeatures {
      flags: parse_advanced_features("DownloadableSnapshot = off\n"),
      loaded: true,
      ..EmulatorFeatures::default()
    };
    assert_eq!(off.userdata_is_qcow2(), Some(false));
  }

  #[test]
  fn an_absent_flag_is_unknown_never_off() {
    let f = parsed();
    assert_eq!(f.is_on("NoSuchFeatureFlag"), None);
    assert_eq!(f.get("NoSuchFeatureFlag"), None);
    // And an entirely empty file cannot answer either.
    assert_eq!(EmulatorFeatures::default().userdata_is_qcow2(), None);
  }

  #[test]
  fn accepts_the_boolean_spellings_and_rejects_junk() {
    let f = EmulatorFeatures {
      flags: parse_advanced_features("A = ON\nB = True\nC = 1\nD = OFF\nE = 0\nF = maybe\n"),
      loaded: true,
      ..EmulatorFeatures::default()
    };
    assert_eq!(f.is_on("A"), Some(true));
    assert_eq!(f.is_on("B"), Some(true));
    assert_eq!(f.is_on("C"), Some(true));
    assert_eq!(f.is_on("D"), Some(false));
    assert_eq!(f.is_on("E"), Some(false));
    assert_eq!(f.is_on("F"), None);
  }

  #[test]
  fn section_headers_and_blank_lines_are_skipped() {
    let flags = parse_advanced_features("\n[section]\n\nKey = value\n");
    assert_eq!(flags.len(), 1);
    assert_eq!(flags.get("Key").map(String::as_str), Some("value"));
  }

  #[test]
  fn a_later_duplicate_wins() {
    let flags = parse_advanced_features("Vulkan = off\nVulkan = on\n");
    assert_eq!(flags.get("Vulkan").map(String::as_str), Some("on"));
  }

  #[test]
  fn missing_file_reports_an_error_and_no_flags() {
    let dir = tempfile::TempDir::new().expect("tempdir");
    let features = load(dir.path());
    assert!(!features.loaded);
    assert!(features.flags.is_empty());
    assert!(features.error.is_some());
    // Unknown, not "off".
    assert_eq!(features.userdata_is_qcow2(), None);
  }

  #[test]
  fn load_reads_a_real_file_from_the_expected_path() {
    let dir = tempfile::TempDir::new().expect("tempdir");
    let lib = dir.path().join("emulator").join("lib");
    std::fs::create_dir_all(&lib).expect("mkdir");
    std::fs::write(lib.join("advancedFeatures.ini"), REAL_EXCERPT).expect("write");

    let features = load(dir.path());
    assert!(features.loaded);
    assert_eq!(
      features.flags.len(),
      parse_advanced_features(REAL_EXCERPT).len()
    );
    assert_eq!(features.get("WiFiPacketStream"), Some("off"));
    assert_eq!(features.userdata_is_qcow2(), Some(true));
  }

  #[test]
  fn path_is_emulator_lib_advanced_features_ini() {
    let path = advanced_features_path(Path::new("/sdk"));
    assert!(path.ends_with("advancedFeatures.ini"));
    assert!(path.parent().is_some_and(|p| p.ends_with("lib")));
  }
}
