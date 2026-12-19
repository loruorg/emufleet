//! A bounded set of strings associated with common Android virtual machines.
//!
//! FingerprintJS-Android is a raw-signal collector, not an attestation service.
//! This scanner supports local diagnostics and generated-profile consistency
//! tests only. Finding no listed string does not establish physical hardware,
//! certification, or Play Integrity.

/// Case-insensitive substrings recorded by the local diagnostic scanner.
///
/// Sources: the goldfish/ranchu system-image identity, Genymotion/BlueStacks/
/// VirtualBox strings, the default AOSP `Build` values, and the zeroed default
/// radio identifiers that stock emulators expose.
pub const EMULATOR_TELLS: &[&str] = &[
  // QEMU / goldfish / ranchu (the AOSP emulator kernels + HALs)
  "goldfish",
  "ranchu",
  "qemu",
  "vbox",
  "virtualbox",
  // Generic AOSP / SDK build identity
  "generic",
  "sdk_gphone",
  "sdk_google",
  "google_sdk",
  "android sdk built for",
  "emulator",
  "emu64",
  // GPU software rasterizers used by the emulator
  "swiftshader",
  "android emulator opengl",
  "google swiftshader",
  // Competing emulators / farms
  "genymotion",
  "bluestacks",
  "nox",
  "andy",
  "droid4x",
  "ttvm", // Andy/TTVM
  "vphone",
  "microvirt", // MEmu
  // Goldfish sensor/input vendor + names
  "the android open source project",
  "goldfish virtual input",
  "qwerty2",
  // x86 / hypervisor tells that surface in /proc/cpuinfo on a QEMU x86 guest.
  // (A real ARM handset's cpuinfo never contains these.)
  "hypervisor",
  "genuineintel",
  "authenticamd",
  // Zeroed default radio/hardware identifiers
  "000000000000000",      // default IMEI (15 zeros)
  "0000000000000000",     // default 16-hex ANDROID_ID / serial
  "89014103211118510720", // well-known emulator test ICCID
  "15555215554",          // emulator default phone number prefix
];

/// A diagnostic match: which listed virtualization token appeared in a value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tell {
  pub token: &'static str,
  pub value: String,
}

/// Scan a single value for a listed virtualization token. Returns the first
/// token found, or `None` when no listed token appears. Case-insensitive.
pub fn scan(value: &str) -> Option<Tell> {
  let haystack = value.to_ascii_lowercase();
  for &token in EMULATOR_TELLS {
    let matched = if token == "nox" {
      haystack.match_indices(token).any(|(index, _)| {
        index == 0
          || !haystack[..index]
            .chars()
            .next_back()
            .is_some_and(|character| character.is_ascii_alphanumeric())
      })
    } else {
      haystack.contains(token)
    };
    if matched {
      return Some(Tell {
        token,
        value: value.to_string(),
      });
    }
  }
  None
}

/// Whether an ABI string matches the diagnostic's x86 virtualization rule.
/// This is applied only to ABI fields because "x86" is short enough to
/// false-match unrelated identifiers.
pub fn abi_is_tell(abi: &str) -> bool {
  abi.to_ascii_lowercase().contains("x86")
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn flags_goldfish_and_ranchu() {
    assert!(scan("ranchu").is_some());
    assert!(scan("Goldfish 3-axis Accelerometer").is_some());
    assert_eq!(
      scan("Goldfish 3-axis Accelerometer").unwrap().token,
      "goldfish"
    );
  }

  #[test]
  fn flags_generic_sdk_fingerprint() {
    let fp = "google/sdk_gphone64_arm64/emu64a:14/UE1A.230829.036/11228894:userdebug/dev-keys";
    assert!(scan(fp).is_some());
  }

  #[test]
  fn flags_zeroed_imei() {
    assert!(scan("000000000000000").is_some());
  }

  #[test]
  fn pixel_fixture_contains_no_listed_token() {
    let fp = "google/husky/husky:14/AP1A.240505.004/11583682:user/release-keys";
    assert!(scan(fp).is_none());
  }

  #[test]
  fn samsung_fixture_contains_no_listed_token() {
    assert!(scan("SM-S928B").is_none());
    assert!(scan("samsung").is_none());
    assert!(scan("Bosch").is_none());
    assert!(scan("Samsung Knox 3.10").is_none());
  }

  #[test]
  fn nox_product_token_uses_a_left_boundary() {
    assert_eq!(scan("NoxPlayer 7").unwrap().token, "nox");
    assert_eq!(scan("vendor/nox_x86").unwrap().token, "nox");
  }

  #[test]
  fn is_case_insensitive() {
    assert!(scan("RANCHU").is_some());
    assert!(scan("SwiftShader").is_some());
  }
}
