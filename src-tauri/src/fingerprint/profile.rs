use super::android_version;
use super::emulator_tells::{Tell, scan};
use super::hardware::{self, Hardware};
use super::identifiers::{self, Identifiers};
use super::rng::Rng;
use crate::catalog::DevicePreset;

pub const PROFILE_SCHEMA_VERSION: u16 = 2;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceProfile {
  pub schema_version: u16,
  pub brand: String,
  pub manufacturer: String,
  pub model: String,
  pub device: String,
  pub product: String,
  pub board: String,
  pub platform: String,
  pub hardware: String,
  pub soc_manufacturer: String,
  pub soc_model: String,
  pub gpu_vendor: String,
  pub gpu_renderer: String,
  pub release_version: String,
  pub sdk_int: u8,
  pub first_api_level: u8,
  pub build_id: String,
  pub build_incremental: String,
  pub security_patch: String,
  pub build_type: String,
  pub build_tags: String,
  pub fingerprint: String,
  pub kernel_version: String,
  pub abi: String,
  pub abilist: String,
  pub abilist64: String,
  pub abilist32: String,
  pub density: u16,
  pub ram_mb: u16,
  pub storage_gb: u16,
  pub cpu_cores: u8,
  pub battery_mah: u32,
  pub camera_count: u8,
  pub sensors: Vec<(String, String)>,
  pub identifiers: Identifiers,
}

fn brand_props(brand: &str) -> (String, String) {
  let pair: (&str, &str) = match brand {
    "google" => ("google", "Google"),
    "samsung" => ("samsung", "samsung"),
    "oneplus" => ("OnePlus", "OnePlus"),
    "xiaomi" => ("Xiaomi", "Xiaomi"),
    "poco" => ("POCO", "Xiaomi"),
    "redmi" => ("Redmi", "Xiaomi"),
    "oppo" => ("OPPO", "OPPO"),
    "vivo" => ("vivo", "vivo"),
    "iqoo" => ("iQOO", "vivo"),
    "realme" => ("realme", "realme"),
    "motorola" => ("motorola", "motorola"),
    "sony" => ("Sony", "Sony"),
    "asus" => ("asus", "asus"),
    "huawei" => ("HUAWEI", "HUAWEI"),
    "honor" => ("HONOR", "HONOR"),
    "nothing" => ("Nothing", "Nothing"),
    "nokia" => ("Nokia", "HMD Global"),
    "lg" => ("lge", "LGE"),
    "lenovo" => ("Lenovo", "LENOVO"),
    "htc" => ("htc", "HTC"),
    other => {
      let titled = titlecase(other);
      return (titled.clone(), titled);
    }
  };
  (pair.0.to_string(), pair.1.to_string())
}

fn titlecase(s: &str) -> String {
  let mut c = s.chars();
  match c.next() {
    None => String::new(),
    Some(first) => first.to_uppercase().collect::<String>() + c.as_str(),
  }
}

fn model_override(id: &str) -> Option<&'static str> {
  Some(match id {
    "samsung-galaxy-s20-2020" => "SM-G980F",
    "samsung-galaxy-s20-plus-2020" => "SM-G985F",
    "samsung-galaxy-s20-ultra-2020" => "SM-G988B",
    "samsung-galaxy-s21-2021" => "SM-G991B",
    "samsung-galaxy-s21-plus-2021" => "SM-G996B",
    "samsung-galaxy-s21-ultra-2021" => "SM-G998B",
    "samsung-galaxy-s22-2022" => "SM-S901B",
    "samsung-galaxy-s22-plus-2022" => "SM-S906B",
    "samsung-galaxy-s22-ultra-2022" => "SM-S908B",
    "samsung-galaxy-s23-2023" => "SM-S911B",
    "samsung-galaxy-s23-plus-2023" => "SM-S916B",
    "samsung-galaxy-s23-ultra-2023" => "SM-S918B",
    "samsung-galaxy-s24-2024" => "SM-S921B",
    "samsung-galaxy-s24-plus-2024" => "SM-S926B",
    "samsung-galaxy-s24-ultra-2024" => "SM-S928B",
    "samsung-galaxy-s25-2025" => "SM-S931B",
    "samsung-galaxy-s25-plus-2025" => "SM-S936B",
    "samsung-galaxy-s25-ultra-2025" => "SM-S938B",
    "samsung-galaxy-z-fold-5-2023" => "SM-F946B",
    "samsung-galaxy-z-flip-5-2023" => "SM-F731B",
    "oneplus-11-2023" => "CPH2449",
    "oneplus-12-2024" => "CPH2581",
    "oneplus-13-2025" => "CPH2653",
    "oneplus-open-2023" => "CPH2551",
    "xiaomi-14-2024" => "23127PN0CG",
    "xiaomi-14-pro-2024" => "23116PN5BC",
    "xiaomi-14-ultra-2024" => "24030PN60G",
    _ => return None,
  })
}

fn strip_year_suffix(name: &str) -> &str {
  if let Some(idx) = name.rfind(" (")
    && name.ends_with(')')
  {
    let inner = &name[idx + 2..name.len() - 1];
    if inner.len() == 4 && inner.bytes().all(|b| b.is_ascii_digit()) {
      return &name[..idx];
    }
  }
  name
}

fn derive_model(preset: &DevicePreset, brand_display: &str) -> String {
  if let Some(m) = model_override(&preset.id) {
    return m.to_string();
  }
  let no_year = strip_year_suffix(&preset.display_name);
  for prefix in [brand_display, preset.brand] {
    if no_year.len() > prefix.len()
      && no_year[..prefix.len()].eq_ignore_ascii_case(prefix)
      && no_year.as_bytes()[prefix.len()] == b' '
    {
      return no_year[prefix.len() + 1..].to_string();
    }
  }
  no_year.to_string()
}

fn abilists(abi: &str) -> (String, String, String) {
  match abi {
    "arm64-v8a" => ("arm64-v8a".into(), "arm64-v8a".into(), "".into()),
    "armeabi-v7a" => ("armeabi-v7a".into(), "".into(), "armeabi-v7a".into()),
    "x86_64" => ("x86_64".into(), "x86_64".into(), "".into()),
    "x86" => ("x86".into(), "".into(), "x86".into()),
    other => (other.to_string(), other.to_string(), "".into()),
  }
}

fn gen_build_id(rng: &mut Rng, prefix: &str, security_patch: &str) -> String {
  let digit = rng.below(9) + 1;
  const LETTERS: &[u8] = b"ABCD";
  let letter = LETTERS[rng.below(LETTERS.len() as u64) as usize] as char;
  let date = security_patch.replace('-', "");
  let nnn = rng.below(1000);
  format!("{prefix}{digit}{letter}.{}.{nnn:03}", &date[2..])
}

fn gen_kernel_version(rng: &mut Rng, api_level: u8, android_major: &str) -> String {
  let versions: &[(u32, u32)] = match api_level {
    0..=28 => &[(4, 9), (4, 14)],
    29..=30 => &[(4, 14), (4, 19)],
    31..=32 => &[(5, 4), (5, 10)],
    33..=34 => &[(5, 10), (5, 15)],
    _ => &[(5, 15), (6, 1)],
  };
  let (major, minor) = *rng.choice(versions);
  let patch = rng.below(200);
  let n = rng.below(30);
  let ghash = rng.hex(12);
  let abn = rng.digits(8, true);
  format!("{major}.{minor}.{patch}-android{android_major}-{n}-g{ghash}-ab{abn}")
}

fn android_major(release: &str) -> String {
  release.split('.').next().unwrap_or(release).to_string()
}

fn first_api_level(year: u16, current_api: u8) -> u8 {
  let launch_api = match year {
    0..=2017 => 26,
    2018 => 27,
    2019 => 28,
    2020 => 29,
    2021 => 30,
    2022 => 31,
    2023 => 33,
    2024 => 34,
    2025 => 35,
    _ => 36,
  };
  launch_api.min(current_api)
}

pub fn generate(preset: &DevicePreset, api_level: u8, abi: &str, seed: &str) -> DeviceProfile {
  let hw: Hardware = hardware::resolve(preset);
  let rel = android_version::for_api(api_level);
  let (brand, manufacturer) = brand_props(preset.brand);
  let brand_display = match preset.brand {
    "samsung" => "Samsung".to_string(),
    _ => titlecase(preset.brand),
  };
  let model = derive_model(preset, &brand_display);

  let domain_seed = format!("v{PROFILE_SCHEMA_VERSION}|{}|{seed}", preset.id);
  let mut rng = Rng::from_seed(&format!("{domain_seed}|build"));
  let build_id = gen_build_id(&mut rng, rel.build_prefix, rel.security_patch);
  let build_incremental = rng.digits(8, true);
  let major = android_major(rel.version);
  let kernel_version = gen_kernel_version(&mut rng, api_level, &major);

  let device = hw.codename.clone();
  let product = hw.product.clone();
  let fingerprint = format!(
    "{brand}/{product}/{device}:{release}/{build_id}/{incr}:{typ}/{tags}",
    release = rel.version,
    incr = build_incremental,
    typ = "user",
    tags = "release-keys",
  );

  let (abilist, abilist64, abilist32) = abilists(abi);

  let sensors = hw
    .soc
    .sensors
    .iter()
    .map(|s| (s.name.to_string(), s.vendor.to_string()))
    .collect();

  DeviceProfile {
    schema_version: PROFILE_SCHEMA_VERSION,
    brand,
    manufacturer,
    model,
    device,
    product,
    board: hw.soc.board.to_string(),
    platform: hw.soc.platform.to_string(),
    hardware: hw.codename.to_string(),
    soc_manufacturer: hw.soc.soc_manufacturer.to_string(),
    soc_model: hw.soc.soc_model.to_string(),
    gpu_vendor: hw.soc.gpu_vendor.to_string(),
    gpu_renderer: hw.soc.gpu_renderer.to_string(),
    release_version: rel.version.to_string(),
    sdk_int: api_level,
    first_api_level: first_api_level(preset.year, api_level),
    build_id,
    build_incremental,
    security_patch: rel.security_patch.to_string(),
    build_type: "user".to_string(),
    build_tags: "release-keys".to_string(),
    fingerprint,
    kernel_version,
    abi: abi.to_string(),
    abilist,
    abilist64,
    abilist32,
    density: preset.density,
    ram_mb: preset.ram_mb,
    storage_gb: hw.storage_gb,
    cpu_cores: hw.cpu_cores,
    battery_mah: hw.battery_mah,
    camera_count: hw.camera_count,
    sensors,
    identifiers: identifiers::generate_for_brand(
      &format!("{domain_seed}|identifiers"),
      preset.brand,
    ),
  }
}

impl DeviceProfile {
  pub fn scannable_fields(&self) -> Vec<(String, String)> {
    let mut f = vec![
      ("brand".to_string(), self.brand.clone()),
      ("manufacturer".to_string(), self.manufacturer.clone()),
      ("model".to_string(), self.model.clone()),
      ("device".to_string(), self.device.clone()),
      ("product".to_string(), self.product.clone()),
      ("board".to_string(), self.board.clone()),
      ("platform".to_string(), self.platform.clone()),
      ("hardware".to_string(), self.hardware.clone()),
      (
        "soc_manufacturer".to_string(),
        self.soc_manufacturer.clone(),
      ),
      ("soc_model".to_string(), self.soc_model.clone()),
      ("gpu_vendor".to_string(), self.gpu_vendor.clone()),
      ("gpu_renderer".to_string(), self.gpu_renderer.clone()),
      ("fingerprint".to_string(), self.fingerprint.clone()),
      ("kernel_version".to_string(), self.kernel_version.clone()),
      ("build_id".to_string(), self.build_id.clone()),
      ("abilist".to_string(), self.abilist.clone()),
    ];
    for (label, value) in [
      ("android_id", &self.identifiers.android_id),
      ("serial", &self.identifiers.serial),
      ("imei", &self.identifiers.imei),
      ("imsi", &self.identifiers.imsi),
      ("iccid", &self.identifiers.iccid),
      ("phone_number", &self.identifiers.phone_number),
      ("wifi_mac", &self.identifiers.wifi_mac),
      ("bluetooth_mac", &self.identifiers.bluetooth_mac),
      ("gsf_id", &self.identifiers.gsf_id),
      ("gaid", &self.identifiers.gaid),
      ("media_drm_id", &self.identifiers.media_drm_id),
      ("carrier", &self.identifiers.carrier),
      ("locale", &self.identifiers.locale),
      ("timezone", &self.identifiers.timezone),
    ] {
      f.push((label.to_string(), value.clone()));
    }
    for (i, (name, vendor)) in self.sensors.iter().enumerate() {
      f.push((format!("sensor[{i}].name"), name.clone()));
      f.push((format!("sensor[{i}].vendor"), vendor.clone()));
    }
    f
  }

  pub fn self_check(&self) -> Vec<(String, Tell)> {
    let mut tells = Vec::new();
    for (label, value) in self.scannable_fields() {
      if let Some(t) = scan(&value) {
        tells.push((label, t));
      }
    }
    if super::emulator_tells::abi_is_tell(&self.abi) {
      tells.push((
        "abi".to_string(),
        Tell {
          token: "x86",
          value: self.abilist.clone(),
        },
      ));
    }
    tells
  }

  pub fn expected_fingerprint(&self) -> String {
    format!(
      "{}/{}/{}:{}/{}/{}:{}/{}",
      self.brand,
      self.product,
      self.device,
      self.release_version,
      self.build_id,
      self.build_incremental,
      self.build_type,
      self.build_tags
    )
  }

  pub fn coherence_errors(&self) -> Vec<String> {
    let mut errors = Vec::new();
    let release = android_version::for_api(self.sdk_int);
    if self.schema_version != PROFILE_SCHEMA_VERSION {
      errors.push("schema_version".to_string());
    }
    if self.fingerprint != self.expected_fingerprint() {
      errors.push("fingerprint".to_string());
    }
    if self.release_version != release.version {
      errors.push("release_version".to_string());
    }
    if self.security_patch != release.security_patch {
      errors.push("security_patch".to_string());
    }
    if !self.build_id.starts_with(release.build_prefix) {
      errors.push("build_id".to_string());
    }
    if self.first_api_level > self.sdk_int {
      errors.push("first_api_level".to_string());
    }
    if self.abilist.split(',').next() != Some(self.abi.as_str()) {
      errors.push("abilist".to_string());
    }
    if !self
      .identifiers
      .imsi
      .starts_with(&format!("{}{}", self.identifiers.mcc, self.identifiers.mnc))
    {
      errors.push("imsi".to_string());
    }
    if !self
      .identifiers
      .locale
      .ends_with(&self.identifiers.country_iso.to_ascii_uppercase())
    {
      errors.push("locale".to_string());
    }
    if self.ram_mb == 0
      || self.storage_gb == 0
      || self.cpu_cores == 0
      || self.battery_mah == 0
      || self.camera_count == 0
      || self.sensors.is_empty()
    {
      errors.push("hardware".to_string());
    }
    errors
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::catalog::find_preset;
  use std::collections::HashSet;

  fn profile_for(id: &str) -> DeviceProfile {
    let p = find_preset(id).expect("preset exists");
    generate(&p, 34, "arm64-v8a", "test-seed-1")
  }

  #[test]
  fn pixel_8_pro_profile_is_coherent() {
    let prof = profile_for("google-pixel-8-pro-2023");
    assert_eq!(prof.brand, "google");
    assert_eq!(prof.manufacturer, "Google");
    assert_eq!(prof.model, "Pixel 8 Pro");
    assert_eq!(prof.device, "husky");
    assert!(prof.fingerprint.starts_with("google/husky/husky:14/"));
    assert!(prof.fingerprint.ends_with(":user/release-keys"));
    assert!(prof.gpu_renderer.contains("Mali"));
    assert!(prof.coherence_errors().is_empty());
  }

  #[test]
  fn samsung_ultra_reports_sm_model_code() {
    let prof = profile_for("samsung-galaxy-s24-ultra-2024");
    assert_eq!(prof.model, "SM-S928B");
    assert_eq!(prof.manufacturer, "samsung");
    assert!(prof.gpu_renderer.contains("Adreno"));
  }

  #[test]
  fn arm64_profile_passes_self_check() {
    let prof = profile_for("google-pixel-8-pro-2023");
    let tells = prof.self_check();
    assert!(tells.is_empty(), "unexpected tells: {tells:?}");
  }

  #[test]
  fn x86_abi_is_flagged_as_a_tell() {
    let p = find_preset("google-pixel-8-pro-2023").unwrap();
    let prof = generate(&p, 34, "x86_64", "seed");
    let tells = prof.self_check();
    assert!(
      tells.iter().any(|(label, _)| label == "abi"),
      "x86_64 abi should be flagged as an emulator tell"
    );
  }

  #[test]
  fn fingerprint_release_matches_api_level() {
    let p = find_preset("google-pixel-8-pro-2023").unwrap();
    let prof = generate(&p, 33, "arm64-v8a", "seed");
    assert!(prof.fingerprint.contains(":13/"));
    assert_eq!(prof.release_version, "13");
  }

  #[test]
  fn same_seed_is_stable() {
    let a = profile_for("google-pixel-9-2024");
    let b = profile_for("google-pixel-9-2024");
    assert_eq!(a.fingerprint, b.fingerprint);
    assert_eq!(a.identifiers.android_id, b.identifiers.android_id);
    assert_eq!(a, b);
  }

  #[test]
  fn seed_changes_build_and_identifier_persona() {
    let preset = find_preset("google-pixel-9-2024").unwrap();
    let profiles: Vec<_> = (0..128)
      .map(|i| generate(&preset, 34, "arm64-v8a", &format!("seed-{i}")))
      .collect();
    assert_eq!(
      profiles
        .iter()
        .map(|profile| &profile.fingerprint)
        .collect::<HashSet<_>>()
        .len(),
      128
    );
    assert_eq!(
      profiles
        .iter()
        .map(|profile| &profile.identifiers.android_id)
        .collect::<HashSet<_>>()
        .len(),
      128
    );
    assert!(
      profiles
        .iter()
        .map(|profile| &profile.identifiers.locale)
        .collect::<HashSet<_>>()
        .len()
        >= 5
    );
  }

  #[test]
  fn build_tuple_uses_release_patch_date() {
    let profile = profile_for("google-pixel-8-pro-2023");
    let patch_date = profile.security_patch.replace('-', "");
    assert_eq!(&profile.build_id[5..11], &patch_date[2..]);
    assert_eq!(profile.fingerprint, profile.expected_fingerprint());
    assert!(profile.first_api_level <= profile.sdk_int);
  }

  #[test]
  fn generated_profile_is_scoped_by_preset() {
    let pixel = profile_for("google-pixel-9-2024");
    let samsung = profile_for("samsung-galaxy-s24-ultra-2024");
    assert_ne!(pixel.identifiers, samsung.identifiers);
    assert_ne!(pixel.device, samsung.device);
    assert_ne!(pixel.product, samsung.product);
  }

  #[test]
  fn every_catalog_device_arm64_profile_is_tell_free() {
    for preset in crate::catalog::DEVICE_CATALOG.iter() {
      let prof = generate(preset, 34, "arm64-v8a", &format!("seed-{}", preset.id));
      let tells = prof.self_check();
      assert!(
        tells.is_empty(),
        "{} produced emulator tells: {:?}",
        preset.id,
        tells
      );
      assert!(
        prof.coherence_errors().is_empty(),
        "{} has incoherent fields: {:?}",
        preset.id,
        prof.coherence_errors()
      );
    }
  }
}
