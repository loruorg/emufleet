//! Mapping from Android API level to the release metadata a fingerprint must be
//! consistent with: the marketing version string, a realistic build-id prefix,
//! and a plausible security-patch date.
//!
//! FingerprintJS reads `Build.VERSION.RELEASE`, `Build.VERSION.SDK_INT`,
//! `Build.FINGERPRINT` and the security patch (indirectly). These must agree
//! with each other; a device claiming SDK 34 but release "13" is an obvious
//! inconsistency. We hard-code the table rather than compute dates at runtime
//! because the sandbox has no wall clock and, more importantly, the values must
//! be stable and reproducible.

/// Release metadata for one API level.
pub struct Release {
  pub api: u8,
  /// `Build.VERSION.RELEASE`, e.g. "14".
  pub version: &'static str,
  /// Two-letter build-id prefix used by AOSP for this dessert, e.g. "UP" for
  /// Android 14 QPR builds. Used to synthesize a format-valid `ro.build.id`.
  pub build_prefix: &'static str,
  /// A plausible, correctly-formatted security patch date (YYYY-MM-DD) that a
  /// real device on this release could report. Not tied to a real OTA — good
  /// enough to satisfy format + internal-consistency checks. For genuine Play
  /// Integrity you would substitute a real published patch level.
  pub security_patch: &'static str,
}

/// The supported release table. Covers the range EmuFleet can realistically run
/// (Android 8.0 / API 26 through Android 16 / API 36). Newer entries first.
const RELEASES: &[Release] = &[
  Release {
    api: 36,
    version: "16",
    build_prefix: "BP",
    security_patch: "2025-09-05",
  },
  Release {
    api: 35,
    version: "15",
    build_prefix: "AP",
    security_patch: "2025-03-05",
  },
  Release {
    api: 34,
    version: "14",
    build_prefix: "UP",
    security_patch: "2024-08-05",
  },
  Release {
    api: 33,
    version: "13",
    build_prefix: "TP",
    security_patch: "2023-08-05",
  },
  Release {
    api: 32,
    version: "12",
    build_prefix: "SP",
    security_patch: "2022-08-05",
  },
  Release {
    api: 31,
    version: "12",
    build_prefix: "SP",
    security_patch: "2022-02-05",
  },
  Release {
    api: 30,
    version: "11",
    build_prefix: "RP",
    security_patch: "2021-08-05",
  },
  Release {
    api: 29,
    version: "10",
    build_prefix: "QP",
    security_patch: "2020-08-05",
  },
  Release {
    api: 28,
    version: "9",
    build_prefix: "PP",
    security_patch: "2019-08-05",
  },
  Release {
    api: 27,
    version: "8.1.0",
    build_prefix: "OP",
    security_patch: "2018-08-05",
  },
  Release {
    api: 26,
    version: "8.0.0",
    build_prefix: "OP",
    security_patch: "2017-12-05",
  },
];

/// Look up release metadata for an API level. Falls back to the closest
/// supported level (clamped to the table range) so an unusual image never
/// produces an empty version string.
pub fn for_api(api: u8) -> &'static Release {
  if let Some(r) = RELEASES.iter().find(|r| r.api == api) {
    return r;
  }
  // Clamp: below the lowest -> lowest; above the highest -> highest.
  let lowest = RELEASES.last().expect("release table non-empty");
  let highest = RELEASES.first().expect("release table non-empty");
  if api < lowest.api { lowest } else { highest }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn known_levels_map_correctly() {
    assert_eq!(for_api(34).version, "14");
    assert_eq!(for_api(33).version, "13");
    assert_eq!(for_api(31).version, "12");
    assert_eq!(for_api(36).version, "16");
  }

  #[test]
  fn security_patch_is_well_formed() {
    for r in RELEASES {
      let parts: Vec<&str> = r.security_patch.split('-').collect();
      assert_eq!(
        parts.len(),
        3,
        "patch {} for api {}",
        r.security_patch,
        r.api
      );
      assert_eq!(parts[0].len(), 4);
      assert_eq!(parts[1].len(), 2);
      assert_eq!(parts[2].len(), 2);
      assert!(
        r.security_patch
          .chars()
          .all(|c| c.is_ascii_digit() || c == '-')
      );
    }
  }

  #[test]
  fn unknown_api_clamps() {
    assert_eq!(for_api(99).api, 36); // above range -> highest
    assert_eq!(for_api(10).api, 26); // below range -> lowest
  }
}
