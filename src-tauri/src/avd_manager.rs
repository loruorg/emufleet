//! Native AVD (Android Virtual Device) management. Replaces the
//! `avdmanager create avd` shellout: writes a `config.ini` describing the
//! virtual hardware, copies the system image's `userdata.img` into the AVD
//! directory so the emulator has a writable disk, and emits the sibling
//! pointer `.ini` file that the emulator looks for via `ANDROID_AVD_HOME`.

use crate::avd::limits;
use crate::catalog::DevicePreset;
use crate::device::{Device, DeviceStatus};
use crate::sdk::api_level::ApiLevel;
use chrono::Utc;
use std::fs;
use std::path::Path;
use uuid::Uuid;

/// The longest device name, in characters.
pub const MAX_NAME_CHARS: usize = 64;

/// The user data of a new device: 6 GiB.
pub const DATA_PARTITION_BYTES: u64 = 6 * 1024 * 1024 * 1024;

/// Check a device name the user gave, and return it trimmed.
///
/// The name lands in `config.ini` as `avd.ini.displayname=<name>`. A line
/// break in it starts a new key, so an API client could add hardware keys to
/// the file. Every control character is refused for the same reason.
pub fn validate_display_name(name: &str) -> Result<&str, String> {
  let name = name.trim();
  if name.is_empty() {
    return Err("Give the device a name.".to_string());
  }
  if name.chars().count() > MAX_NAME_CHARS {
    return Err(format!(
      "A device name can have at most {MAX_NAME_CHARS} characters."
    ));
  }
  if name.chars().any(char::is_control) {
    return Err("A device name cannot contain line breaks or control characters.".to_string());
  }
  Ok(name)
}

/// Image families that cannot back a phone, tablet or foldable: TV, Wear,
/// Automotive, desktop and XR.
pub fn tag_suits_handheld(tag: &str) -> bool {
  let tag = tag.to_ascii_lowercase();
  !["tv", "wear", "automotive", "desktop", "xr"]
    .iter()
    .any(|family| tag.contains(family))
}

/// The image an AVD boots, as a package path, read from its `config.ini`.
///
/// This is the truth for a device: the record keeps only the whole API
/// number, and `android-36` and `android-36.1` are different images.
pub fn image_package_of(avd_dir: &Path) -> Option<String> {
  let config = fs::read_to_string(avd_dir.join("config.ini")).ok()?;
  let sysdir = config
    .lines()
    .find_map(|line| line.trim().strip_prefix("image.sysdir.1="))?;
  let parts: Vec<&str> = sysdir
    .trim()
    .trim_end_matches(['/', '\\'])
    .split(['/', '\\'])
    .collect();
  match parts.as_slice() {
    ["system-images", level, tag, abi] => Some(format!("system-images;{level};{tag};{abi}")),
    _ => None,
  }
}

/// Avdmanager-compatible mapping from ABI string to `hw.cpu.arch` value.
fn cpu_arch_for_abi(abi: &str) -> String {
  match abi {
    "arm64-v8a" => "arm64",
    "armeabi-v7a" => "arm",
    "x86_64" => "x86_64",
    "x86" => "x86",
    other => other,
  }
  .to_string()
}

/// Human-readable label for the system-image tag, mirroring what avdmanager
/// would have stamped into config.ini's `tag.display`.
fn tag_display(tag: &str) -> String {
  match tag {
    "google_apis" => "Google APIs",
    "google_apis_playstore" => "Google Play",
    "default" | "android" => "Default Android System Image",
    "android-tv" => "Android TV",
    "android-wear" => "Wear OS",
    "google_atd" => "Automated Test Device",
    "aosp_atd" => "AOSP Automated Test Device",
    "google_apis_atd" => "Google APIs Automated Test Device",
    other => other,
  }
  .to_string()
}

fn line_ending() -> &'static str {
  if cfg!(target_os = "windows") {
    "\r\n"
  } else {
    "\n"
  }
}

fn playstore_enabled(tag: &str) -> &'static str {
  if tag == "google_apis_playstore" {
    "true"
  } else {
    "false"
  }
}

/// The `hw.initialOrientation` a panel is natively in.
///
/// Lower case, deliberately: `emulator/lib/hardware-properties.ini` declares
/// `enum = portrait, landscape`, and the emulator compares the value against
/// `"landscape"`. A capitalised `Landscape` would silently mean portrait.
///
/// Hardcoding portrait was wrong for the landscape-native templates the
/// catalog ships: `pixel_fold` is 2208x1840 and `pixel_tablet` is 2560x1600.
fn initial_orientation(width: u16, height: u16) -> &'static str {
  if width > height {
    "landscape"
  } else {
    "portrait"
  }
}

/// Everything that describes an AVD about to be created.
///
/// Grouped rather than passed as seven positional parameters: `display_name`,
/// `abi`, `tag` and `gpu_mode` are all `&str` and were trivially swappable at a
/// call site, and swapping `tag` with `abi` produces an AVD that looks right
/// and never boots.
#[derive(Debug, Clone, Copy)]
pub struct NewAvd<'a> {
  pub preset: &'a DevicePreset,
  /// The user's own label. The only thing that reaches
  /// `avd.ini.displayname`; before this split both keys carried the raw
  /// identifier, so a device the user called "Pixel" showed up as
  /// `emufleet_<uuid>` everywhere outside EmuFleet's own list.
  pub display_name: &'a str,
  /// The full level, so `36.1` stays apart from `36`.
  pub api_level: &'a ApiLevel,
  pub abi: &'a str,
  pub tag: &'a str,
  /// `hw.gpu.mode` to freeze into `config.ini`. The emulator's own `-gpu auto`
  /// defers to this value, so a wrong one here silently pins the AVD to a
  /// software rasteriser for the rest of its life. Callers pass what
  /// `crate::hostcheck` measured, which is never `auto`.
  pub gpu_mode: &'a str,
}

/// Build the body of `config.ini` for a new AVD. Returns the file content as
/// a single string. Same field set avdmanager produces, with the dimension
/// overrides baked in from the preset.
///
/// `avd_id` is the sanitised filesystem/AVD identifier (`emufleet_<uuid>`) and
/// must stay machine-safe.
fn build_config_ini(spec: &NewAvd<'_>, avd_id: &str) -> String {
  let NewAvd {
    preset,
    display_name,
    api_level,
    abi,
    tag,
    gpu_mode,
  } = *spec;
  let cpu_arch = cpu_arch_for_abi(abi);
  let tag_display_str = tag_display(tag);
  let hardware = crate::fingerprint::hardware::resolve(preset);
  // A preset can ask for more than this computer has; the device would not
  // boot, or would starve the host.
  let cores = u32::from(hardware.cpu_cores).min(limits::max_cores());
  let ram_mb = u32::from(preset.ram_mb).min(limits::host_ram_cap_mb(limits::host_ram_mb()));
  let mut lines: Vec<String> = Vec::new();
  lines.push(format!("AvdId={avd_id}"));
  lines.push(format!("PlayStore.enabled={}", playstore_enabled(tag)));
  lines.push(format!("abi.type={abi}"));
  lines.push("avd.ini.encoding=UTF-8".to_string());
  lines.push(format!("avd.ini.displayname={display_name}"));
  lines.push(format!("disk.dataPartition.size={DATA_PARTITION_BYTES}"));
  lines.push("hw.accelerometer=yes".to_string());
  lines.push("hw.arc=false".to_string());
  // The microphone is off until the user turns it on: an open input can move
  // Bluetooth headphones into call mode. `lifecycle::launch` writes the
  // device's own setting before each start.
  lines.push(format!("{AUDIO_INPUT_KEY}=no"));
  lines.push("hw.battery=yes".to_string());
  lines.push("hw.camera.back=virtualscene".to_string());
  lines.push("hw.camera.front=emulated".to_string());
  lines.push(format!("hw.cpu.arch={cpu_arch}"));
  lines.push(format!("hw.cpu.ncore={cores}"));
  lines.push("hw.dPad=no".to_string());
  lines.push(format!("hw.device.manufacturer={}", preset.brand));
  // The catalog's own kebab id ("google-pixel-10-2025") is not an Android
  // device-definition id and the emulator cannot resolve it. `avd_device_id`
  // is documented as exactly the id avdmanager understands ("pixel_8").
  lines.push(format!("hw.device.name={}", preset.avd_device_id));
  lines.push("hw.gps=yes".to_string());
  lines.push("hw.gpu.enabled=yes".to_string());
  lines.push(format!("hw.gpu.mode={gpu_mode}"));
  lines.push(format!(
    "hw.initialOrientation={}",
    initial_orientation(preset.width, preset.height)
  ));
  lines.push("hw.keyboard=no".to_string());
  lines.push(format!("hw.lcd.density={}", preset.density));
  lines.push(format!("hw.lcd.height={}", preset.height));
  lines.push(format!("hw.lcd.width={}", preset.width));
  lines.push("hw.mainKeys=no".to_string());
  lines.push(format!("hw.ramSize={ram_mb}"));
  lines.push("hw.sdCard=no".to_string());
  lines.push("hw.sensor.proximity=yes".to_string());
  lines.extend(hinge_lines(preset.form_factor));
  lines.push("hw.sensors.orientation=yes".to_string());
  lines.push("hw.trackBall=no".to_string());
  lines.push(format!(
    "image.sysdir.1=system-images/{}/{tag}/{abi}/",
    api_level.dir_name()
  ));
  lines.push("runtime.network.latency=none".to_string());
  lines.push("runtime.network.speed=full".to_string());
  lines.push("showDeviceFrame=no".to_string());
  lines.push("skin.dynamic=yes".to_string());
  lines.push(format!("skin.name={}x{}", preset.width, preset.height));
  lines.push("skin.path=_no_skin".to_string());
  lines.push(format!("tag.display={tag_display_str}"));
  lines.push(format!("tag.id={tag}"));
  lines.push("vm.heapSize=256".to_string());
  lines.join(line_ending())
}

/// The `hw.sensor.hinge.*` block that makes a foldable actually fold. Empty for
/// every other form factor.
///
/// **Without these keys a foldable is a portrait phone.** The hinge sensor is
/// read at boot, `sensor status` reports `hinge-angle0` as `disabled.`, the
/// console's `fold` returns *no reply at all* (so a client blocks to its
/// deadline and loses its pooled connection), and `posture` has nothing to act
/// on. Every catalog foldable shipped that way, because nothing wrote these.
///
/// Every key name below is verbatim from this SDK's
/// `emulator/lib/hardware-properties.ini`, which is the authority. (Its own
/// descriptions carry two Google misspellings, of "enable" and "angle"; the
/// KEY names below are what matter and they are exact.)
///
/// ```text
/// name        = hw.sensor.hinge          type = boolean  default = no
/// name        = hw.sensor.hinge.count    type = integer  default = 0
/// name        = hw.sensor.hinge.type     type = integer  0 (horizontal) and 1 (vertical)
/// name        = hw.sensor.hinge.sub_type type = integer  0 (invisible hinge, fold on screen) and 1 (hinge)
/// name        = hw.sensor.hinge.ranges   type = string   e.g., 0-360, 0-180 for two sensors
/// name        = hw.sensor.hinge.defaults type = string   e.g., 180, 90 for two sensors
/// name        = hw.sensor.hinge.areas    type = string   percentage_of_screen-width, e.g., 33.3-0
/// name        = hw.sensor.posture_list   type = string   0: unknown, 1: closed, 2: half-open, 3: open, 4: flipped, 5: tent
/// name        = hw.sensor.hinge_angles_posture_definitions  type = string
/// ```
///
/// Note that the last two are **not** under the `hw.sensor.hinge.` prefix,
/// which is easy to get wrong.
///
/// The values describe a book-style fold (Pixel Fold, Z Fold): one horizontal
/// invisible hinge down the middle of the screen, opening 0°–180°, defaulting
/// to open. The posture ids are the emulator's own, confirmed from the
/// `posture` verb's usage string, and are exactly the ids
/// [`crate::widgets::posture`] sends. **The key names are settled; the angle
/// values are derived from the formats documented above rather than copied from
/// a Google-shipped foldable AVD, because this machine has none.**
fn hinge_lines(form_factor: crate::catalog::FormFactor) -> Vec<String> {
  if form_factor != crate::catalog::FormFactor::Foldable {
    return Vec::new();
  }
  [
    "hw.sensor.hinge=yes",
    "hw.sensor.hinge.count=1",
    // 0 = horizontal: the fold runs across the screen, not down it.
    "hw.sensor.hinge.type=0",
    // 0 = invisible hinge, folding on the screen itself rather than beside it.
    "hw.sensor.hinge.sub_type=0",
    "hw.sensor.hinge.ranges=0-180",
    // Open, so a device that is never folded behaves exactly as it does today.
    "hw.sensor.hinge.defaults=180",
    // Halfway across the display, in the documented
    // `percentage_of_screen-width` form.
    "hw.sensor.hinge.areas=50-0",
    // 1 closed, 2 half-opened, 3 opened. Flipped and tent belong to a
    // clamshell, and claiming them here would offer a posture this hinge
    // cannot reach.
    "hw.sensor.posture_list=1, 2, 3",
    "hw.sensor.hinge_angles_posture_definitions=0-30, 30-150, 150-180",
  ]
  .iter()
  .map(|line| (*line).to_string())
  .collect()
}

/// The `.ini` pointer file the emulator looks for under `$ANDROID_AVD_HOME`.
/// Format mirrors what `avdmanager create avd` emits:
/// ```text
/// avd.ini.encoding=UTF-8
/// path=/abs/path/to/<name>.avd
/// path.rel=<name>.avd
/// target=android-<api>
/// ```
fn build_pointer_ini(
  avd_path: &Path,
  api_level: &ApiLevel,
  basename: &str,
) -> Result<String, String> {
  let abs = avd_path
    .canonicalize()
    .unwrap_or_else(|_| avd_path.to_path_buf());
  let abs_str = abs
    .to_str()
    .ok_or("avd path is not valid utf-8")?
    .to_string();
  let mut lines = Vec::new();
  lines.push("avd.ini.encoding=UTF-8".to_string());
  lines.push(format!("path={abs_str}"));
  lines.push(format!("path.rel={basename}.avd"));
  lines.push(format!("target={}", api_level.dir_name()));
  Ok(lines.join(line_ending()))
}

/// Create a new AVD on disk. Writes the AVD's data dir and its pointer .ini
/// alongside, then returns the in-memory `Device` record to be persisted.
pub fn create_avd(
  sdk_path: &Path,
  devices_dir: &Path,
  spec: &NewAvd<'_>,
) -> Result<Device, String> {
  let NewAvd {
    preset,
    display_name,
    api_level,
    abi,
    tag,
    ..
  } = *spec;
  let display_name = validate_display_name(display_name)?;
  let spec = &NewAvd {
    display_name,
    ..*spec
  };
  let api_major = api_level
    .major_u16()
    .ok_or_else(|| format!("Android {api_level} has no API number, so it cannot back a device."))?;
  if !tag_suits_handheld(tag) {
    return Err(format!(
      "A {} image cannot back a phone, tablet or foldable.",
      tag_display(tag)
    ));
  }
  // Fail here instead of surfacing the emulator's opaque boot error.
  let sys_img_dir = sdk_path
    .join("system-images")
    .join(api_level.dir_name())
    .join(tag)
    .join(abi);
  if !sys_img_dir.join("system.img").exists() {
    return Err(format!(
      "system image system-images;{};{tag};{abi} is not installed",
      api_level.dir_name()
    ));
  }

  let id = Uuid::new_v4().to_string();
  let avd_name = format!("emufleet_{id}");
  let avd_basename = avd_name.clone();
  let avd_path = devices_dir.join(format!("{avd_basename}.avd"));
  let pointer_path = devices_dir.join(format!("{avd_basename}.ini"));

  fs::create_dir_all(&avd_path).map_err(|e| format!("create avd dir: {e}"))?;

  let userdata_src = sys_img_dir.join("userdata.img");
  let userdata_dst = avd_path.join("userdata.img");
  if userdata_src.exists() {
    fs::copy(&userdata_src, &userdata_dst).map_err(|e| format!("copy userdata.img: {e}"))?;
  }

  // Use native line endings so Windows tooling can inspect generated configs.
  let config_body = build_config_ini(spec, &avd_name);
  fs::write(avd_path.join("config.ini"), config_body)
    .map_err(|e| format!("write config.ini: {e}"))?;

  let pointer_body = build_pointer_ini(&avd_path, api_level, &avd_basename)?;
  fs::write(&pointer_path, pointer_body).map_err(|e| format!("write pointer ini: {e}"))?;

  Ok(Device {
    id,
    display_name: display_name.to_string(),
    avd_name,
    preset_id: preset.id.to_string(),
    api_level: api_major,
    abi: abi.to_string(),
    tag: tag.to_string(),
    status: DeviceStatus::Stopped,
    port: 0,
    created_at: Utc::now().to_rfc3339(),
    // Runtime bookkeeping this module does not own. `instance_id` is stamped
    // by the caller once the record is about to be stored.
    ..Device::default()
  })
}

/// The `config.ini` key of the host microphone.
pub const AUDIO_INPUT_KEY: &str = "hw.audioInput";

/// Write the microphone setting into an AVD's `config.ini`. The file is only
/// written when the value changes.
pub fn apply_microphone(avd_dir: &Path, on: bool) -> Result<(), String> {
  let path = avd_dir.join("config.ini");
  let mut ini = crate::avd::ini::IniFile::load(&path)?;
  let value = if on { "yes" } else { "no" };
  if ini.get(AUDIO_INPUT_KEY) == Some(value) {
    return Ok(());
  }
  ini.set(AUDIO_INPUT_KEY, value)?;
  ini.save(&path)
}

/// Remove an AVD's on-disk data: both the `.avd` directory and the sibling
/// `.ini` pointer file. A missing file is success; anything else is reported.
///
/// The failure had to become visible. Both results used to be discarded with
/// `let _ =`, and on Windows a locked `.avd` is the *normal* outcome when the
/// AVD was started outside EmuFleet: a file opened without `FILE_SHARE_DELETE`
/// cannot be unlinked, so the delete failed, the record was dropped anyway, and
/// gigabytes were left on disk with the pointer still advertising the AVD to
/// `avdmanager` and Android Studio — and no record left to retry from.
pub fn delete_avd_files(devices_dir: &Path, avd_name: &str) -> Result<(), String> {
  let avd_path = devices_dir.join(format!("{avd_name}.avd"));
  let pointer_path = devices_dir.join(format!("{avd_name}.ini"));
  report_unless_missing(fs::remove_dir_all(&avd_path), &avd_path)?;
  report_unless_missing(fs::remove_file(&pointer_path), &pointer_path)
}

/// A delete that found nothing to delete has succeeded. Every other error is
/// the user's to see, with the reason it is most often theirs to fix.
fn report_unless_missing(result: std::io::Result<()>, path: &Path) -> Result<(), String> {
  match result {
    Ok(()) => Ok(()),
    Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
    Err(error) => Err(format!(
      "could not delete {}: {error}. The emulator may still have it open; stop it and try again.",
      path.display()
    )),
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::catalog::FormFactor;
  use tempfile::TempDir;

  /// Stands in for what `crate::hostcheck` measures at runtime. `hostcheck`
  /// owns the real decision and has its own tests pinning it away from `auto`;
  /// this module only has to prove the value it is handed lands verbatim in
  /// `config.ini`.
  const TEST_GPU_MODE: &str = "host";

  fn pixel_preset() -> DevicePreset {
    DevicePreset {
      id: "google-pixel-8-2023".to_string(),
      brand: "google",
      display_name: "Google Pixel 8 (2023)".to_string(),
      year: 2023,
      avd_device_id: "pixel_8",
      width: 1080,
      height: 2400,
      density: 428,
      ram_mb: 4096,
      form_factor: FormFactor::Phone,
      verified_dims: false,
    }
  }

  fn install_fake_system_image(sdk: &Path, api: &str, tag: &str, abi: &str) {
    let p = sdk
      .join("system-images")
      .join(format!("android-{api}"))
      .join(tag)
      .join(abi);
    fs::create_dir_all(&p).expect("mkdir");
    fs::write(p.join("system.img"), vec![0u8; 16]).expect("system.img");
    fs::write(p.join("userdata.img"), vec![0xAA; 32]).expect("userdata.img");
  }

  fn tablet_preset() -> DevicePreset {
    DevicePreset {
      id: "google-pixel-tablet-2023".to_string(),
      brand: "google",
      display_name: "Google Pixel Tablet (2023)".to_string(),
      year: 2023,
      avd_device_id: "pixel_tablet",
      width: 2560,
      height: 1600,
      density: 276,
      ram_mb: 6144,
      form_factor: FormFactor::Tablet,
      verified_dims: true,
    }
  }

  fn foldable_preset() -> DevicePreset {
    DevicePreset {
      id: "google-pixel-fold-2023".to_string(),
      brand: "google",
      display_name: "Google Pixel Fold (2023)".to_string(),
      year: 2023,
      avd_device_id: "pixel_fold",
      width: 1840,
      height: 2208,
      density: 380,
      ram_mb: 8192,
      form_factor: FormFactor::Foldable,
      verified_dims: true,
    }
  }

  fn api34() -> &'static ApiLevel {
    static LEVEL: std::sync::OnceLock<ApiLevel> = std::sync::OnceLock::new();
    LEVEL.get_or_init(|| ApiLevel::from_number(34))
  }

  /// A spec with everything but the fields a given test cares about pinned.
  fn spec_for<'a>(preset: &'a DevicePreset, abi: &'a str, tag: &'a str) -> NewAvd<'a> {
    NewAvd {
      preset,
      display_name: "My Pixel",
      api_level: api34(),
      abi,
      tag,
      gpu_mode: TEST_GPU_MODE,
    }
  }

  fn config_for(preset: &DevicePreset) -> String {
    build_config_ini(
      &spec_for(preset, "arm64-v8a", "google_apis"),
      "emufleet_abc",
    )
  }

  #[test]
  fn config_ini_includes_dimensions_and_image_sysdir() {
    let body = config_for(&pixel_preset());
    assert!(body.contains("hw.lcd.width=1080"));
    assert!(body.contains("hw.lcd.height=2400"));
    assert!(body.contains("hw.lcd.density=428"));
    assert!(body.contains("hw.ramSize=4096"));
    assert!(body.contains("hw.cpu.arch=arm64"));
    assert!(body.contains("hw.keyboard=no"));
    assert!(body.contains("image.sysdir.1=system-images/android-34/google_apis/arm64-v8a/"));
    assert!(body.contains("tag.id=google_apis"));
    assert!(body.contains("tag.display=Google APIs"));
    assert!(body.contains("abi.type=arm64-v8a"));
  }

  #[test]
  fn config_ini_marks_playstore_only_for_playstore_tag() {
    let preset = pixel_preset();
    let body = build_config_ini(&spec_for(&preset, "x86_64", "google_apis_playstore"), "x");
    assert!(body.contains("PlayStore.enabled=true"));
    let body2 = build_config_ini(&spec_for(&preset, "x86_64", "google_apis"), "x");
    assert!(body2.contains("PlayStore.enabled=false"));
  }

  /// `AvdId` has to stay the sanitised identifier the filesystem and the
  /// emulator use, but the display name is the user's own label and must not
  /// be overwritten by it.
  #[test]
  fn the_avd_id_and_the_users_display_name_are_separate_keys() {
    let body = config_for(&pixel_preset());
    assert!(body.contains("AvdId=emufleet_abc"), "{body}");
    assert!(body.contains("avd.ini.displayname=My Pixel"), "{body}");
    assert!(
      !body.contains("avd.ini.displayname=emufleet_abc"),
      "the raw identifier must not leak into the display name: {body}"
    );
  }

  /// The catalog id is not an Android device-definition id; `avd_device_id`
  /// is.
  #[test]
  fn hw_device_name_uses_the_avdmanager_device_id() {
    let body = config_for(&pixel_preset());
    assert!(body.contains("hw.device.name=pixel_8"), "{body}");
    assert!(
      !body.contains("hw.device.name=google-pixel-8-2023"),
      "{body}"
    );
  }

  /// `hw.gpu.mode` must be whatever the caller measured, verbatim. It is never
  /// derived here and never `auto`: `emulator -help-gpu` states that `-gpu
  /// auto` defers to this very key, so a bad value freezes into the AVD for
  /// life. `crate::hostcheck::gpu` owns the choice and pins it away from
  /// `auto` in its own tests.
  #[test]
  fn the_gpu_mode_is_a_parameter_that_lands_verbatim() {
    let body = config_for(&pixel_preset());
    assert!(
      body.contains(&format!("hw.gpu.mode={TEST_GPU_MODE}")),
      "{body}"
    );
    let preset = pixel_preset();
    let overridden = build_config_ini(
      &NewAvd {
        gpu_mode: "swiftshader_indirect",
        ..spec_for(&preset, "arm64-v8a", "google_apis")
      },
      "x",
    );
    assert!(
      overridden.contains("hw.gpu.mode=swiftshader_indirect"),
      "{overridden}"
    );
  }

  #[test]
  fn orientation_follows_the_panel_rather_than_being_hardcoded() {
    assert!(config_for(&pixel_preset()).contains("hw.initialOrientation=portrait"));
    // pixel_tablet is 2560x1600 and pixel_fold is 2208x1840: both native
    // landscape.
    assert!(config_for(&tablet_preset()).contains("hw.initialOrientation=landscape"));
    assert_eq!(initial_orientation(2208, 1840), "landscape");
    assert_eq!(initial_orientation(1080, 2400), "portrait");
    // A square panel is portrait, matching the emulator's own default.
    assert_eq!(initial_orientation(1000, 1000), "portrait");
  }

  /// The emulator compares against the lower-case `"landscape"`, so a
  /// capitalised value would silently mean portrait.
  #[test]
  fn orientation_is_written_in_the_case_the_emulator_compares_against() {
    for (width, height) in [(1080u16, 2400u16), (2560, 1600)] {
      let value = initial_orientation(width, height);
      assert_eq!(value, value.to_lowercase());
    }
  }

  #[test]
  fn cpu_arch_for_abi_known_mappings() {
    assert_eq!(cpu_arch_for_abi("arm64-v8a"), "arm64");
    assert_eq!(cpu_arch_for_abi("armeabi-v7a"), "arm");
    assert_eq!(cpu_arch_for_abi("x86_64"), "x86_64");
    assert_eq!(cpu_arch_for_abi("x86"), "x86");
  }

  #[test]
  fn create_avd_rejects_missing_system_image() {
    let sdk = TempDir::new().expect("tempdir");
    let devices = TempDir::new().expect("tempdir");
    let preset = pixel_preset();
    let err = create_avd(
      sdk.path(),
      devices.path(),
      &NewAvd {
        display_name: "my-pixel",
        ..spec_for(&preset, "arm64-v8a", "google_apis")
      },
    )
    .expect_err("should fail without sys image");
    assert!(err.contains("system image"));
  }

  #[test]
  fn create_avd_writes_config_ini_and_pointer_and_userdata() {
    let sdk = TempDir::new().expect("tempdir");
    let devices = TempDir::new().expect("tempdir");
    install_fake_system_image(sdk.path(), "34", "google_apis", "arm64-v8a");

    let preset = pixel_preset();
    let device = create_avd(
      sdk.path(),
      devices.path(),
      &NewAvd {
        display_name: "my-pixel",
        ..spec_for(&preset, "arm64-v8a", "google_apis")
      },
    )
    .expect("create ok");

    let avd_dir = devices.path().join(format!("{}.avd", device.avd_name));
    let pointer = devices.path().join(format!("{}.ini", device.avd_name));
    assert!(avd_dir.join("config.ini").exists());
    assert!(avd_dir.join("userdata.img").exists());
    assert!(pointer.exists());

    let config = fs::read_to_string(avd_dir.join("config.ini")).expect("read config");
    assert!(config.contains("hw.lcd.width=1080"));
    assert!(config.contains(&format!("AvdId={}", device.avd_name)));
    assert!(
      config.contains("avd.ini.displayname=my-pixel"),
      "the name the user typed must reach config.ini: {config}"
    );
    assert_eq!(device.display_name, "my-pixel");

    let pointer_body = fs::read_to_string(&pointer).expect("read pointer");
    assert!(pointer_body.contains("avd.ini.encoding=UTF-8"));
    assert!(pointer_body.contains("target=android-34"));
    assert!(pointer_body.contains(&format!("path.rel={}.avd", device.avd_name)));
  }

  #[test]
  fn create_avd_copies_userdata_bytes() {
    let sdk = TempDir::new().expect("tempdir");
    let devices = TempDir::new().expect("tempdir");
    install_fake_system_image(sdk.path(), "34", "google_apis", "arm64-v8a");

    let preset = pixel_preset();
    let device = create_avd(
      sdk.path(),
      devices.path(),
      &NewAvd {
        display_name: "my-pixel",
        ..spec_for(&preset, "arm64-v8a", "google_apis")
      },
    )
    .expect("create ok");

    let copied = fs::read(
      devices
        .path()
        .join(format!("{}.avd/userdata.img", device.avd_name)),
    )
    .expect("read");
    assert_eq!(copied, vec![0xAAu8; 32]);
  }

  #[test]
  fn a_dotted_level_makes_a_device_on_its_own_image() {
    let sdk = TempDir::new().expect("tempdir");
    let devices = TempDir::new().expect("tempdir");
    install_fake_system_image(sdk.path(), "36", "google_apis", "arm64-v8a");
    install_fake_system_image(sdk.path(), "36.1", "google_apis", "arm64-v8a");
    let preset = pixel_preset();
    let level = ApiLevel::parse("36.1").expect("level");
    let device = create_avd(
      sdk.path(),
      devices.path(),
      &NewAvd {
        api_level: &level,
        ..spec_for(&preset, "arm64-v8a", "google_apis")
      },
    )
    .expect("create");
    assert_eq!(device.api_level, 36);
    let avd = devices.path().join(format!("{}.avd", device.avd_name));
    let config = fs::read_to_string(avd.join("config.ini")).expect("config");
    assert!(
      config.contains("image.sysdir.1=system-images/android-36.1/google_apis/arm64-v8a/"),
      "{config}"
    );
    assert_eq!(
      image_package_of(&avd).as_deref(),
      Some("system-images;android-36.1;google_apis;arm64-v8a")
    );
    let pointer =
      fs::read_to_string(devices.path().join(format!("{}.ini", device.avd_name))).expect("ini");
    assert!(pointer.contains("target=android-36.1"), "{pointer}");
  }

  #[test]
  fn a_codename_level_cannot_back_a_device() {
    let sdk = TempDir::new().expect("tempdir");
    let devices = TempDir::new().expect("tempdir");
    install_fake_system_image(sdk.path(), "CANARY", "google_apis", "arm64-v8a");
    let preset = pixel_preset();
    let level = ApiLevel::parse("CANARY").expect("level");
    let error = create_avd(
      sdk.path(),
      devices.path(),
      &NewAvd {
        api_level: &level,
        ..spec_for(&preset, "arm64-v8a", "google_apis")
      },
    )
    .expect_err("no number");
    assert!(error.contains("no API number"), "{error}");
  }

  #[test]
  fn a_tv_or_wear_image_cannot_back_a_phone() {
    assert!(tag_suits_handheld("google_apis_playstore"));
    assert!(tag_suits_handheld("default"));
    assert!(tag_suits_handheld("google_apis_ps16k"));
    for tag in [
      "android-tv",
      "google-tv",
      "android-wear",
      "android-automotive",
      "android-desktop",
      "google-xr",
    ] {
      assert!(!tag_suits_handheld(tag), "{tag}");
    }
    let sdk = TempDir::new().expect("tempdir");
    let devices = TempDir::new().expect("tempdir");
    install_fake_system_image(sdk.path(), "34", "android-tv", "arm64-v8a");
    let preset = pixel_preset();
    let error = create_avd(
      sdk.path(),
      devices.path(),
      &spec_for(&preset, "arm64-v8a", "android-tv"),
    )
    .expect_err("tv refused");
    assert!(error.contains("Android TV"), "{error}");
  }

  #[test]
  fn a_name_with_a_line_break_is_refused() {
    assert_eq!(validate_display_name("  Pixel  ").expect("ok"), "Pixel");
    assert!(validate_display_name("   ").is_err());
    assert!(validate_display_name("Pixel\nhw.ramSize=99999").is_err());
    assert!(validate_display_name("Pi\rxel").is_err());
    assert!(validate_display_name("Pixel\u{0}").is_err());
    assert!(validate_display_name(&"a".repeat(MAX_NAME_CHARS)).is_ok());
    assert!(validate_display_name(&"a".repeat(MAX_NAME_CHARS + 1)).is_err());
    assert!(validate_display_name("Пиксель 9 ✓").is_ok());

    let sdk = TempDir::new().expect("tempdir");
    let devices = TempDir::new().expect("tempdir");
    install_fake_system_image(sdk.path(), "34", "google_apis", "arm64-v8a");
    let preset = pixel_preset();
    let error = create_avd(
      sdk.path(),
      devices.path(),
      &NewAvd {
        display_name: "x\nhw.gpu.mode=off",
        ..spec_for(&preset, "arm64-v8a", "google_apis")
      },
    )
    .expect_err("refused at the boundary");
    assert!(error.contains("line breaks"), "{error}");
  }

  #[test]
  fn the_image_of_a_device_is_read_from_its_config() {
    let dir = TempDir::new().expect("tempdir");
    fs::write(
      dir.path().join("config.ini"),
      "abi.type=x86_64\r\nimage.sysdir.1=system-images\\android-35\\default\\x86_64\\\r\n",
    )
    .expect("write");
    assert_eq!(
      image_package_of(dir.path()).as_deref(),
      Some("system-images;android-35;default;x86_64")
    );
    fs::write(dir.path().join("config.ini"), "abi.type=x86_64\n").expect("write");
    assert_eq!(image_package_of(dir.path()), None);
    assert_eq!(image_package_of(&dir.path().join("missing")), None);
  }

  #[test]
  fn delete_avd_files_removes_dir_and_pointer() {
    let dir = TempDir::new().expect("tempdir");
    let avd = dir.path().join("emufleet_test.avd");
    let pointer = dir.path().join("emufleet_test.ini");
    fs::create_dir_all(&avd).expect("mkdir");
    fs::write(avd.join("config.ini"), b"stub").expect("write");
    fs::write(&pointer, b"stub").expect("write");

    delete_avd_files(dir.path(), "emufleet_test").expect("delete");
    assert!(!avd.exists());
    assert!(!pointer.exists());
  }

  /// AVDs minted before the rename keep their `voidhum_<uuid>` name forever:
  /// the name is persisted on the Device record and every consumer reads the
  /// record rather than recomputing it from the id. Deleting one must still
  /// find its files.
  #[test]
  fn delete_avd_files_resolves_a_legacy_prefixed_name() {
    let dir = TempDir::new().expect("tempdir");
    let legacy_name = "voidhum_11111111-2222-3333-4444-555555555555";
    let avd = dir.path().join(format!("{legacy_name}.avd"));
    let pointer = dir.path().join(format!("{legacy_name}.ini"));
    fs::create_dir_all(&avd).expect("mkdir");
    fs::write(avd.join("config.ini"), b"stub").expect("write");
    fs::write(&pointer, b"stub").expect("write");

    let device = Device {
      id: "11111111-2222-3333-4444-555555555555".to_string(),
      display_name: "Legacy pixel".to_string(),
      avd_name: legacy_name.to_string(),
      preset_id: "google-pixel-8-2023".to_string(),
      api_level: 34,
      abi: "arm64-v8a".to_string(),
      tag: "google_apis".to_string(),
      status: DeviceStatus::Stopped,
      port: 0,
      created_at: "2026-05-18T00:00:00Z".to_string(),
      ..Device::default()
    };

    delete_avd_files(dir.path(), &device.avd_name).expect("delete");
    assert!(!avd.exists(), "legacy AVD dir should be removed");
    assert!(!pointer.exists(), "legacy pointer .ini should be removed");
  }

  #[test]
  fn delete_avd_files_is_idempotent() {
    let dir = TempDir::new().expect("tempdir");
    delete_avd_files(dir.path(), "emufleet_nonexistent").expect("a missing AVD is not a failure");
  }

  /// Without these keys the emulator reads no hinge at boot, `sensor status`
  /// reports `hinge-angle0` as `disabled.`, and the console's `fold` returns no
  /// reply at all — so a foldable preset produced a portrait phone. Every key
  /// name is verbatim from the SDK's own `hardware-properties.ini`.
  #[test]
  fn a_foldable_gets_the_hinge_keys_that_make_it_fold() {
    let preset = foldable_preset();
    let ini = build_config_ini(
      &spec_for(&preset, "arm64-v8a", "google_apis"),
      "emufleet_fold",
    );
    for expected in [
      "hw.sensor.hinge=yes",
      "hw.sensor.hinge.count=1",
      "hw.sensor.hinge.type=0",
      "hw.sensor.hinge.sub_type=0",
      "hw.sensor.hinge.ranges=0-180",
      "hw.sensor.hinge.defaults=180",
      "hw.sensor.hinge.areas=50-0",
      // These two are deliberately NOT under the `hw.sensor.hinge.` prefix,
      // which is the easiest thing to get wrong here.
      "hw.sensor.posture_list=1, 2, 3",
      "hw.sensor.hinge_angles_posture_definitions=0-30, 30-150, 150-180",
    ] {
      assert!(
        ini.lines().any(|line| line == expected),
        "{expected} missing from config.ini:\n{ini}"
      );
    }
  }

  /// A hinge on a device that has none would make the emulator advertise a
  /// sensor the guest cannot use, and would offer the user a Fold button for a
  /// phone.
  #[test]
  fn a_phone_and_a_tablet_get_no_hinge_keys_at_all() {
    for preset in [pixel_preset(), tablet_preset()] {
      let ini = build_config_ini(&spec_for(&preset, "arm64-v8a", "google_apis"), "emufleet_x");
      assert!(
        !ini.contains("hw.sensor.hinge"),
        "{} must have no hinge: {ini}",
        preset.display_name
      );
      assert!(!ini.contains("hw.sensor.posture_list"));
    }
  }

  /// The posture ids written here are the ones `widgets::posture` sends, and
  /// the emulator matches them by index. A device advertising `1, 2, 3` must
  /// not be offered `flipped` (4) or `tent` (5), which belong to a clamshell.
  #[test]
  fn the_posture_list_matches_the_ids_the_console_verb_uses() {
    let lines = hinge_lines(FormFactor::Foldable);
    let list = lines
      .iter()
      .find(|line| line.starts_with("hw.sensor.posture_list="))
      .expect("a posture list");
    let ids: Vec<u8> = list
      .trim_start_matches("hw.sensor.posture_list=")
      .split(',')
      .map(|id| id.trim().parse().expect("an id"))
      .collect();
    assert_eq!(ids, vec![1, 2, 3], "closed, half-opened, opened");

    // One angle range per posture, or the emulator cannot map an angle to one.
    let ranges = lines
      .iter()
      .find(|line| line.starts_with("hw.sensor.hinge_angles_posture_definitions="))
      .expect("posture definitions");
    assert_eq!(
      ranges
        .trim_start_matches("hw.sensor.hinge_angles_posture_definitions=")
        .split(',')
        .count(),
      ids.len(),
      "every posture needs an angle range"
    );
  }

  #[test]
  fn a_new_avd_has_the_microphone_off_and_a_start_can_turn_it_on() {
    let dir = tempfile::TempDir::new().expect("tempdir");
    std::fs::write(
      dir.path().join("config.ini"),
      "hw.audioInput=yes\nhw.ramSize=2048\n",
    )
    .expect("write");
    super::apply_microphone(dir.path(), false).expect("off");
    let body = std::fs::read_to_string(dir.path().join("config.ini")).expect("read");
    assert!(body.contains("hw.audioInput=no"), "{body}");
    assert!(body.contains("hw.ramSize=2048"), "{body}");
    super::apply_microphone(dir.path(), true).expect("on");
    let body = std::fs::read_to_string(dir.path().join("config.ini")).expect("read");
    assert!(body.contains("hw.audioInput=yes"), "{body}");
  }
}
