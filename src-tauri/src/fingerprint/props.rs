use super::profile::DeviceProfile;

pub const PROPERTY_CLAIM_SCHEMA_VERSION: u16 = 5;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PropertyClaim {
  pub key: String,
  pub expected: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PropertyClaimManifest {
  pub schema_version: u16,
  pub profile_schema_version: u16,
  pub claims: Vec<PropertyClaim>,
}

const PARTITIONS: &[&str] = &[
  "system",
  "system_ext",
  "vendor",
  "vendor_dlkm",
  "product",
  "odm",
  "odm_dlkm",
  "bootimage",
  "system_dlkm",
];

pub fn property_claim_manifest(p: &DeviceProfile) -> PropertyClaimManifest {
  let mut claims = Vec::new();
  let mut push = |key: &str, expected: &str| {
    claims.push(PropertyClaim {
      key: key.to_string(),
      expected: expected.to_string(),
    })
  };

  push("ro.product.brand", &p.brand);
  push("ro.product.manufacturer", &p.manufacturer);
  push("ro.product.model", &p.model);
  push("ro.product.name", &p.product);
  push("ro.product.device", &p.device);
  push("ro.product.board", &p.board);

  for part in PARTITIONS {
    push(&format!("ro.product.{part}.brand"), &p.brand);
    push(&format!("ro.product.{part}.manufacturer"), &p.manufacturer);
    push(&format!("ro.product.{part}.model"), &p.model);
    push(&format!("ro.product.{part}.name"), &p.product);
    push(&format!("ro.product.{part}.device"), &p.device);
  }

  push("ro.build.fingerprint", &p.fingerprint);
  push("ro.build.id", &p.build_id);
  push("ro.build.display.id", &p.build_id);
  push("ro.build.version.incremental", &p.build_incremental);
  push("ro.build.type", &p.build_type);
  push("ro.build.tags", &p.build_tags);
  push("ro.build.product", &p.device);
  push("ro.build.device", &p.device);
  push("ro.build.characteristics", "default");
  push("ro.build.version.release", &p.release_version);
  push("ro.build.version.release_or_codename", &p.release_version);
  push("ro.build.version.sdk", &p.sdk_int.to_string());
  push("ro.build.version.preview_sdk", "0");
  push("ro.build.version.codename", "REL");
  push("ro.build.version.security_patch", &p.security_patch);
  push("ro.product.first_api_level", &p.first_api_level.to_string());
  push("ro.vendor.api_level", &p.sdk_int.to_string());
  push(
    "ro.build.description",
    &format!(
      "{device}-user {release} {id} {incr} release-keys",
      device = p.device,
      release = p.release_version,
      id = p.build_id,
      incr = p.build_incremental,
    ),
  );
  push("ro.build.flavor", &format!("{}-user", p.device));

  for part in PARTITIONS {
    push(&format!("ro.{part}.build.fingerprint"), &p.fingerprint);
    push(
      &format!("ro.{part}.build.version.incremental"),
      &p.build_incremental,
    );
    if *part != "odm" {
      push(&format!("ro.{part}.build.id"), &p.build_id);
      push(&format!("ro.{part}.build.type"), &p.build_type);
      push(&format!("ro.{part}.build.tags"), &p.build_tags);
      push(
        &format!("ro.{part}.build.version.release"),
        &p.release_version,
      );
      push(
        &format!("ro.{part}.build.version.release_or_codename"),
        &p.release_version,
      );
      push(
        &format!("ro.{part}.build.version.sdk"),
        &p.sdk_int.to_string(),
      );
    }
    if matches!(
      *part,
      "system" | "system_ext" | "product" | "bootimage" | "system_dlkm"
    ) {
      push(
        &format!("ro.{part}.build.version.security_patch"),
        &p.security_patch,
      );
    }
  }

  push("ro.product.cpu.abi", first_abi(&p.abilist));
  push("ro.product.cpu.abilist", &p.abilist);
  push("ro.product.cpu.abilist64", &p.abilist64);
  push("ro.product.cpu.abilist32", &p.abilist32);
  push("ro.board.platform", &p.platform);
  push("ro.hardware", &p.hardware);
  push("ro.soc.manufacturer", &p.soc_manufacturer);
  push("ro.soc.model", &p.soc_model);

  push("ro.serialno", &p.identifiers.serial);
  push(
    "ro.bootloader",
    &format!("{}-1.0-{}", p.device, p.build_incremental),
  );

  push("ro.sf.lcd_density", &p.density.to_string());
  let operator_numeric = format!("{}{}", p.identifiers.mcc, p.identifiers.mnc);
  push("gsm.operator.alpha", &p.identifiers.carrier);
  push("gsm.sim.operator.alpha", &p.identifiers.carrier);
  push("gsm.operator.numeric", &operator_numeric);
  push("gsm.sim.operator.numeric", &operator_numeric);
  push("gsm.operator.iso-country", &p.identifiers.country_iso);
  push("gsm.sim.operator.iso-country", &p.identifiers.country_iso);
  push("persist.sys.locale", &p.identifiers.locale);
  push("persist.sys.timezone", &p.identifiers.timezone);
  push("ro.product.locale", &p.identifiers.locale);
  let (language, region) = p.identifiers.locale.split_once('-').unwrap_or(("en", "US"));
  push("ro.product.locale.language", language);
  push("ro.product.locale.region", region);

  PropertyClaimManifest {
    schema_version: PROPERTY_CLAIM_SCHEMA_VERSION,
    profile_schema_version: p.schema_version,
    claims,
  }
}

pub fn build_prop_map(p: &DeviceProfile) -> Vec<(String, String)> {
  property_claim_manifest(p)
    .claims
    .into_iter()
    .map(|claim| (claim.key, claim.expected))
    .collect()
}

fn first_abi(abilist: &str) -> &str {
  abilist.split(',').next().unwrap_or(abilist)
}

pub fn render_system_prop(p: &DeviceProfile) -> String {
  render_prop_lines(&build_prop_map(p))
}

pub fn render_late_prop(p: &DeviceProfile) -> String {
  const LATE_KEYS: &[&str] = &[
    "gsm.operator.alpha",
    "gsm.sim.operator.alpha",
    "gsm.operator.numeric",
    "gsm.sim.operator.numeric",
    "gsm.operator.iso-country",
    "gsm.sim.operator.iso-country",
    "persist.sys.timezone",
  ];
  let properties = build_prop_map(p)
    .into_iter()
    .filter(|(key, _)| LATE_KEYS.contains(&key.as_str()))
    .collect::<Vec<_>>();
  render_prop_lines(&properties)
}

/// Join property lines with `\n`, on every host.
///
/// These bytes are not a host file: they are `system.prop` and `late.prop`
/// inside a Magisk module, read by the module's own
/// `while IFS='=' read -r PROP VALUE` loop in the guest. Android's shell splits
/// on `\n` and does not strip the `\r`, so a CRLF file makes it call
/// `resetprop -n ro.product.model "Pixel 8 Pro<CR>"` — every property in
/// `late.prop` (which nothing else parses) lands in the guest with a trailing
/// 0x0D, and the fingerprint the module exists to present is corrupt. A module
/// built on Windows produced a different device from the same module built on
/// macOS.
fn render_prop_lines(properties: &[(String, String)]) -> String {
  properties
    .iter()
    .map(|(k, v)| format!("{k}={v}"))
    .collect::<Vec<_>>()
    .join("\n")
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::catalog::find_preset;
  use crate::fingerprint::emulator_tells::scan;
  use crate::fingerprint::profile;
  use std::collections::{HashMap, HashSet};

  fn map_for(id: &str, abi: &str) -> HashMap<String, String> {
    let p = find_preset(id).expect("preset");
    let prof = profile::generate(&p, 34, abi, "prop-seed");
    build_prop_map(&prof).into_iter().collect()
  }

  #[test]
  fn core_identity_props_present_and_consistent() {
    let m = map_for("google-pixel-8-pro-2023", "arm64-v8a");
    assert_eq!(m.get("ro.product.model").unwrap(), "Pixel 8 Pro");
    assert_eq!(m.get("ro.product.brand").unwrap(), "google");
    assert_eq!(m.get("ro.product.device").unwrap(), "husky");
    assert_eq!(m.get("ro.product.vendor.model").unwrap(), "Pixel 8 Pro");
    assert_eq!(
      m.get("ro.vendor.build.fingerprint").unwrap(),
      m.get("ro.build.fingerprint").unwrap()
    );
  }

  #[test]
  fn boot_and_adb_control_properties_are_not_claimed() {
    let m = map_for("google-pixel-8-pro-2023", "arm64-v8a");
    for key in [
      "ro.kernel.qemu",
      "ro.boot.qemu",
      "ro.boot.hardware",
      "ro.debuggable",
      "ro.adb.secure",
      "ro.boot.verifiedbootstate",
      "ro.opengles.version",
      "ro.secure",
      "ro.build.selinux",
      "ro.crypto.state",
    ] {
      assert!(!m.contains_key(key), "{key}");
    }
  }

  #[test]
  fn no_prop_value_contains_an_emulator_tell_on_arm64() {
    let m = map_for("google-pixel-8-pro-2023", "arm64-v8a");
    for (k, v) in &m {
      assert!(scan(v).is_none(), "prop {k} has a tell in its value: {v}");
    }
  }

  #[test]
  fn abi_prop_derives_from_abilist() {
    let m = map_for("google-pixel-8-pro-2023", "arm64-v8a");
    assert_eq!(m.get("ro.product.cpu.abi").unwrap(), "arm64-v8a");
    assert_eq!(m.get("ro.product.cpu.abilist64").unwrap(), "arm64-v8a");
  }

  #[test]
  fn render_system_prop_is_key_value_lines() {
    let p = find_preset("google-pixel-9-2024").unwrap();
    let prof = profile::generate(&p, 34, "arm64-v8a", "s");
    let text = render_system_prop(&prof);
    assert!(text.lines().all(|l| l.contains('=')));
    assert!(text.contains("ro.build.fingerprint=google/"));
  }

  /// The guest reads these files, not the host. Android's shell `read` splits
  /// on `\n` and leaves a `\r` inside the value, so a CRLF module sets every
  /// property but the last with a trailing carriage return — a corrupt
  /// fingerprint that only ever happened for users on Windows. `str::lines()`
  /// strips a trailing `\r`, so the byte has to be checked directly.
  #[test]
  fn property_files_carry_no_carriage_returns_on_any_host() {
    let p = find_preset("google-pixel-9-2024").unwrap();
    let prof = profile::generate(&p, 34, "arm64-v8a", "crlf");
    for (name, body) in [
      ("system.prop", render_system_prop(&prof)),
      ("late.prop", render_late_prop(&prof)),
    ] {
      assert!(
        !body.contains('\r'),
        "{name} must be LF-only: `resetprop` would set the value with a trailing 0x0D"
      );
      assert!(body.contains('\n'), "{name} must still be line separated");
    }
    assert_eq!(
      super::render_prop_lines(&[
        ("a".to_string(), "1".to_string()),
        ("b".to_string(), "2".to_string()),
      ]),
      "a=1\nb=2"
    );
  }

  #[test]
  fn late_properties_are_limited_to_service_owned_persona_values() {
    let p = find_preset("google-pixel-9-2024").unwrap();
    let prof = profile::generate(&p, 34, "arm64-v8a", "late");
    let late = render_late_prop(&prof);
    let keys = late
      .lines()
      .map(|line| line.split_once('=').unwrap().0)
      .collect::<Vec<_>>();
    assert_eq!(
      keys,
      [
        "gsm.operator.alpha",
        "gsm.sim.operator.alpha",
        "gsm.operator.numeric",
        "gsm.sim.operator.numeric",
        "gsm.operator.iso-country",
        "gsm.sim.operator.iso-country",
        "persist.sys.timezone",
      ]
    );
  }

  #[test]
  fn claim_manifest_is_versioned_and_has_unique_keys() {
    let preset = find_preset("google-pixel-9-2024").unwrap();
    let profile = profile::generate(&preset, 34, "arm64-v8a", "manifest");
    let manifest = property_claim_manifest(&profile);
    assert_eq!(manifest.schema_version, PROPERTY_CLAIM_SCHEMA_VERSION);
    assert_eq!(manifest.profile_schema_version, profile.schema_version);
    let unique: HashSet<_> = manifest.claims.iter().map(|claim| &claim.key).collect();
    assert_eq!(unique.len(), manifest.claims.len());
    assert!(manifest.claims.len() >= 160);
  }

  #[test]
  fn partition_claims_only_include_app_visible_properties() {
    let m = map_for("google-pixel-8-pro-2023", "arm64-v8a");
    for part in PARTITIONS {
      assert!(m.contains_key(&format!("ro.{part}.build.fingerprint")));
      assert!(m.contains_key(&format!("ro.{part}.build.version.incremental")));
      assert_eq!(
        m.get(&format!("ro.{part}.build.fingerprint")),
        m.get("ro.build.fingerprint")
      );
    }
    for key in [
      "ro.vendor.build.version.security_patch",
      "ro.vendor_dlkm.build.version.security_patch",
      "ro.odm.build.id",
      "ro.odm.build.type",
      "ro.odm.build.tags",
      "ro.odm.build.version.release",
      "ro.odm.build.version.release_or_codename",
      "ro.odm.build.version.sdk",
      "ro.odm.build.version.security_patch",
      "ro.odm_dlkm.build.version.security_patch",
    ] {
      assert!(!m.contains_key(key), "{key}");
    }
  }

  #[test]
  fn carrier_and_locale_properties_form_one_persona() {
    let preset = find_preset("google-pixel-8-pro-2023").unwrap();
    let profile = profile::generate(&preset, 34, "arm64-v8a", "carrier");
    let m: HashMap<_, _> = build_prop_map(&profile).into_iter().collect();
    let numeric = format!("{}{}", profile.identifiers.mcc, profile.identifiers.mnc);
    assert_eq!(
      m.get("gsm.operator.alpha"),
      Some(&profile.identifiers.carrier)
    );
    assert_eq!(m.get("gsm.operator.numeric"), Some(&numeric));
    assert_eq!(
      m.get("gsm.operator.iso-country"),
      Some(&profile.identifiers.country_iso)
    );
    assert_eq!(
      m.get("persist.sys.locale"),
      Some(&profile.identifiers.locale)
    );
    assert_eq!(
      m.get("persist.sys.timezone"),
      Some(&profile.identifiers.timezone)
    );
  }

  #[test]
  fn generated_map_matches_manifest_exactly() {
    for preset in crate::catalog::DEVICE_CATALOG.iter().take(64) {
      let profile = profile::generate(preset, 34, "arm64-v8a", &preset.id);
      let manifest = property_claim_manifest(&profile);
      let expected: Vec<_> = manifest
        .claims
        .into_iter()
        .map(|claim| (claim.key, claim.expected))
        .collect();
      assert_eq!(build_prop_map(&profile), expected);
    }
  }
}
