//! Generates profile-aligned PlayIntegrityFix and TrickyStore configuration.
//! It does not validate or claim a Play Integrity verdict.

use super::profile::DeviceProfile;

pub const PIF_JSON_PATH: &str = "/data/adb/modules/playintegrityfix/custom.pif.json";
pub const KEYBOX_PATH: &str = "/data/adb/tricky_store/keybox.xml";
pub const TARGET_TXT_PATH: &str = "/data/adb/tricky_store/target.txt";
pub const SECURITY_PATCH_TXT_PATH: &str = "/data/adb/tricky_store/security_patch.txt";

const DEFAULT_TARGET_PACKAGES: &[&str] = &[
  "com.google.android.gms",
  "com.android.vending",
  "com.google.android.gsf",
];

pub fn generate_pif_json(profile: &DeviceProfile) -> String {
  let json = serde_json::json!({
    "FINGERPRINT": profile.fingerprint,
    "MANUFACTURER": profile.manufacturer,
    "MODEL": profile.model,
    "BRAND": profile.brand,
    "PRODUCT": profile.product,
    "DEVICE": profile.device,
    "SECURITY_PATCH": profile.security_patch,
    "ID": profile.build_id,
    "INCREMENTAL": profile.build_incremental,
    "TYPE": profile.build_type,
    "TAGS": profile.build_tags,
    "DEVICE_INITIAL_SDK_INT": profile.first_api_level.to_string(),
    "VERBOSE_LOGS": "false",
  });
  serde_json::to_string_pretty(&json).unwrap_or_else(|_| "{}".to_string())
}

/// The TrickyStore `target.txt`: one package per line. `extra_packages` lets the
/// caller add the specific app under test (e.g. the FingerprintJS playground).
///
/// Each package gets a trailing `!` to force TrickyStore's "generate" mode: an
/// emulator has no hardware TEE, so the default "leaf hack" mode (which rewrites
/// a real TEE leaf) cannot work — the whole chain must be generated from the
/// keybox instead.
pub fn generate_target_txt(extra_packages: &[String]) -> String {
  let mut pkgs: Vec<String> = DEFAULT_TARGET_PACKAGES
    .iter()
    .map(|s| s.to_string())
    .collect();
  for p in extra_packages {
    if !pkgs.iter().any(|l| l == p) {
      pkgs.push(p.clone());
    }
  }
  let mut body = pkgs
    .iter()
    .map(|p| format!("{p}!"))
    .collect::<Vec<_>>()
    .join("\n");
  body.push('\n');
  body
}

/// The TrickyStore `security_patch.txt`. TrickyStore uses it to make the
/// attestation record's patch level match the spoofed build.
pub fn generate_security_patch_txt(profile: &DeviceProfile) -> String {
  // `all=YYYY-MM-DD` applies to every target; the format TrickyStore accepts.
  format!("all={}\n", profile.security_patch)
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub enum KeyboxStatus {
  Unverified,
  Missing,
  Invalid(String),
}

pub fn validate_keybox(contents: Option<&str>) -> KeyboxStatus {
  match contents {
    None => KeyboxStatus::Missing,
    Some(text) => {
      let t = text.trim();
      if t.is_empty() {
        return KeyboxStatus::Missing;
      }
      let looks_like_keybox =
        t.contains("<AndroidAttestation") || (t.contains("<Keybox") && t.contains("<Key"));
      if looks_like_keybox && t.contains("Certificate") {
        KeyboxStatus::Unverified
      } else {
        KeyboxStatus::Invalid(
          "File is not a recognizable keybox.xml (missing Keybox/Certificate elements)".to_string(),
        )
      }
    }
  }
}

/// The full integrity bundle EmuFleet would deploy, as (on-device path → bytes),
/// plus the keybox status. The keybox itself is NOT included — the caller pushes
/// the user's file to [`KEYBOX_PATH`] separately.
pub struct IntegrityBundle {
  pub files: Vec<(String, Vec<u8>)>,
  pub keybox_status: KeyboxStatus,
  pub notes: Vec<String>,
}

/// Assemble the integrity bundle for a profile + optional user keybox contents.
pub fn build_bundle(
  profile: &DeviceProfile,
  extra_target_packages: &[String],
  keybox_contents: Option<&str>,
) -> IntegrityBundle {
  let keybox_status = validate_keybox(keybox_contents);
  let mut notes = vec![
    "Generated files are profile-aligned configuration inputs; EmuFleet does not ship PlayIntegrityFix or TrickyStore.".to_string(),
    "No Play Integrity verdict is inferred from fingerprint, configuration, or keybox-file presence.".to_string(),
    "This emulator remains on Android's virtual-device attestation path; STRONG integrity is not claimed.".to_string(),
  ];
  match &keybox_status {
    KeyboxStatus::Unverified => notes.push(
      "The keybox file has recognizable XML structure, but its keys, certificate chain, validity, and revocation state were not verified.".to_string(),
    ),
    KeyboxStatus::Missing => notes.push("No keybox file was supplied or staged.".to_string()),
    KeyboxStatus::Invalid(why) => notes.push(format!("Keybox invalid: {why}")),
  }

  let files = vec![
    (
      PIF_JSON_PATH.to_string(),
      generate_pif_json(profile).into_bytes(),
    ),
    (
      TARGET_TXT_PATH.to_string(),
      generate_target_txt(extra_target_packages).into_bytes(),
    ),
    (
      SECURITY_PATCH_TXT_PATH.to_string(),
      generate_security_patch_txt(profile).into_bytes(),
    ),
  ];

  IntegrityBundle {
    files,
    keybox_status,
    notes,
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::catalog::find_preset;
  use crate::fingerprint::profile;

  fn pixel() -> DeviceProfile {
    let p = find_preset("google-pixel-8-pro-2023").expect("preset");
    profile::generate(&p, 34, "arm64-v8a", "integ-seed")
  }

  #[test]
  fn pif_json_parses_and_matches_profile() {
    let prof = pixel();
    let text = generate_pif_json(&prof);
    let parsed: serde_json::Value = serde_json::from_str(&text).expect("valid json");
    assert_eq!(parsed["FINGERPRINT"], prof.fingerprint);
    assert_eq!(parsed["MODEL"], "Pixel 8 Pro");
    assert_eq!(parsed["SECURITY_PATCH"], prof.security_patch);
    assert_eq!(parsed["BRAND"], "google");
    assert_eq!(parsed["DEVICE_INITIAL_SDK_INT"], "33");
  }

  #[test]
  fn target_txt_includes_gms_and_extras_in_generate_mode() {
    let txt = generate_target_txt(&["com.example.app".to_string()]);
    // Emulator has no TEE → every target forced to generate-mode with `!`.
    assert!(txt.contains("com.google.android.gms!"));
    assert!(txt.contains("com.android.vending!"));
    assert!(txt.contains("com.example.app!"));
    // No duplicate if the extra is already a default.
    let txt2 = generate_target_txt(&["com.google.android.gms".to_string()]);
    assert_eq!(txt2.matches("com.google.android.gms!").count(), 1);
  }

  #[test]
  fn security_patch_txt_uses_all_prefix() {
    let prof = pixel();
    let txt = generate_security_patch_txt(&prof);
    assert!(txt.starts_with("all="));
    assert!(txt.contains(&prof.security_patch));
  }

  #[test]
  fn missing_keybox_is_flagged() {
    assert_eq!(validate_keybox(None), KeyboxStatus::Missing);
    assert_eq!(validate_keybox(Some("   ")), KeyboxStatus::Missing);
  }

  #[test]
  fn recognizable_keybox_structure_is_unverified() {
    let kb = r#"<?xml version="1.0"?>
<AndroidAttestation>
  <Keybox DeviceID="x"><Key algorithm="ecdsa"><CertificateChain><Certificate>...</Certificate></CertificateChain></Key></Keybox>
</AndroidAttestation>"#;
    assert_eq!(validate_keybox(Some(kb)), KeyboxStatus::Unverified);
  }

  #[test]
  fn garbage_keybox_is_invalid() {
    match validate_keybox(Some("not xml at all")) {
      KeyboxStatus::Invalid(_) => {}
      other => panic!("expected Invalid, got {other:?}"),
    }
  }

  #[test]
  fn bundle_notes_reflect_keybox_state() {
    let prof = pixel();
    let with = build_bundle(
      &prof,
      &[],
      Some(
        "<AndroidAttestation><Keybox><Key><Certificate>x</Certificate></Key></Keybox></AndroidAttestation>",
      ),
    );
    assert_eq!(with.keybox_status, KeyboxStatus::Unverified);
    assert!(with.notes.iter().any(|n| n.contains("were not verified")));

    let without = build_bundle(&prof, &[], None);
    assert_eq!(without.keybox_status, KeyboxStatus::Missing);
    assert!(without.notes.iter().any(|n| n.contains("was supplied")));
    assert_eq!(without.files.len(), 3);
  }
}
