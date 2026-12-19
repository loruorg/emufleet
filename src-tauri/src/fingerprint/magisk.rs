use super::profile::DeviceProfile;
use super::props;
use std::io::Write;

pub struct GeneratedModule {
  pub files: Vec<(String, Vec<u8>)>,
}

const APPLY_SH: &str = r#"#!/system/bin/sh
RESETPROP="$(command -v resetprop 2>/dev/null)"
if [ -z "$RESETPROP" ]; then
  for CANDIDATE in /debug_ramdisk/resetprop /data/adb/magisk/resetprop /data/adb/ksu/bin/resetprop /data/adb/ap/bin/resetprop; do
    [ -x "$CANDIDATE" ] && { RESETPROP="$CANDIDATE"; break; }
  done
fi
[ -z "$RESETPROP" ] && exit 1
while IFS='=' read -r PROP VALUE || [ -n "$PROP" ]; do
  case "$PROP" in ''|'#'*) continue ;; esac
  "$RESETPROP" -n "$PROP" "$VALUE" || exit 1
done < "$1"
"#;

const POST_FS_DATA_SH: &str = r#"#!/system/bin/sh
MODDIR=${0%/*}
sh "${MODDIR}/apply.sh" "${MODDIR}/system.prop"
"#;

const SERVICE_SH: &str = r#"#!/system/bin/sh
MODDIR=${0%/*}
COUNT=0
while [ "$(getprop sys.boot_completed)" != "1" ] && [ "$COUNT" -lt 180 ]; do
  sleep 1
  COUNT=$((COUNT + 1))
done
[ "$(getprop sys.boot_completed)" = "1" ] || exit 1
sh "${MODDIR}/apply.sh" "${MODDIR}/late.prop"
"#;

const CUSTOMIZE_SH: &str = r#"#!/system/bin/sh
SKIPUNZIP=0
ui_print "- EmuFleet device profile"
set_perm_recursive "$MODPATH" 0 0 0755 0644
set_perm "$MODPATH/apply.sh" 0 0 0755
set_perm "$MODPATH/post-fs-data.sh" 0 0 0755
set_perm "$MODPATH/service.sh" 0 0 0755
"#;

const UPDATE_BINARY: &str = r#"#!/sbin/sh
umask 022
OUTFD=$2
ZIPFILE=$3
ui_print() { echo "$1"; }
require_new_magisk() { ui_print "! Magisk v20.4 or newer is required"; exit 1; }
mount /data 2>/dev/null
[ -f /data/adb/magisk/util_functions.sh ] || require_new_magisk
. /data/adb/magisk/util_functions.sh
[ "$MAGISK_VER_CODE" -lt 20400 ] && require_new_magisk
install_module
"#;

const UPDATER_SCRIPT: &str = "#MAGISK\n";

pub fn generate_module(profile: &DeviceProfile, module_id: &str) -> GeneratedModule {
  let module_prop = format!(
    "id={module_id}\n\
     name=EmuFleet Device Profile ({model})\n\
     version={fingerprint}\n\
     versionCode=1\n\
     author=Internet Technology Services LLC\n\
     description=Generated {brand} {model} identity\n",
    model = profile.model,
    fingerprint = profile.fingerprint,
    brand = profile.brand,
  );
  let files = vec![
    ("module.prop".into(), module_prop.into_bytes()),
    (
      "system.prop".into(),
      props::render_system_prop(profile).into_bytes(),
    ),
    (
      "late.prop".into(),
      props::render_late_prop(profile).into_bytes(),
    ),
    ("apply.sh".into(), APPLY_SH.as_bytes().to_vec()),
    (
      "post-fs-data.sh".into(),
      POST_FS_DATA_SH.as_bytes().to_vec(),
    ),
    ("service.sh".into(), SERVICE_SH.as_bytes().to_vec()),
    ("customize.sh".into(), CUSTOMIZE_SH.as_bytes().to_vec()),
    (
      "META-INF/com/google/android/update-binary".into(),
      UPDATE_BINARY.as_bytes().to_vec(),
    ),
    (
      "META-INF/com/google/android/updater-script".into(),
      UPDATER_SCRIPT.as_bytes().to_vec(),
    ),
  ];
  GeneratedModule { files }
}

pub fn zip_module(module: &GeneratedModule) -> Result<Vec<u8>, String> {
  use zip::write::SimpleFileOptions;
  let mut cursor = std::io::Cursor::new(Vec::new());
  {
    let mut zip = zip::ZipWriter::new(&mut cursor);
    for (path, bytes) in &module.files {
      let executable = path.ends_with(".sh") || path.ends_with("update-binary");
      // Unix "made by", so the modes survive a build on a Windows host.
      let options = SimpleFileOptions::default()
        .system(zip::System::Unix)
        .compression_method(zip::CompressionMethod::Deflated)
        .unix_permissions(if executable { 0o755 } else { 0o644 });
      zip
        .start_file(path, options)
        .map_err(|e| format!("zip start {path}: {e}"))?;
      zip
        .write_all(bytes)
        .map_err(|e| format!("zip write {path}: {e}"))?;
    }
    zip.finish().map_err(|e| format!("zip finish: {e}"))?;
  }
  Ok(cursor.into_inner())
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::catalog::find_preset;
  use crate::fingerprint::{emulator_tells::scan, profile};
  use std::collections::HashSet;

  fn module_for(id: &str) -> GeneratedModule {
    let preset = find_preset(id).unwrap();
    let profile = profile::generate(&preset, 34, "arm64-v8a", "magisk-seed");
    generate_module(&profile, "emufleet_device_profile")
  }

  fn file<'a>(module: &'a GeneratedModule, path: &str) -> &'a str {
    let bytes = &module
      .files
      .iter()
      .find(|(name, _)| name == path)
      .unwrap()
      .1;
    std::str::from_utf8(bytes).unwrap()
  }

  #[test]
  fn system_prop_contains_complete_identity() {
    let module = module_for("google-pixel-8-pro-2023");
    let properties = file(&module, "system.prop");
    assert!(properties.contains("ro.product.model=Pixel 8 Pro"));
    assert!(properties.contains("ro.build.fingerprint=google/husky/husky:14/"));
    assert!(properties.contains("ro.vendor.build.id="));
    assert!(properties.contains("ro.serialno="));
    assert!(!properties.contains("ro.kernel.qemu"));
    assert!(!properties.contains("ro.debuggable"));
  }

  #[test]
  fn scripts_apply_properties_after_boot() {
    let module = module_for("google-pixel-8-pro-2023");
    let post_fs = file(&module, "post-fs-data.sh");
    assert!(post_fs.contains("\"${MODDIR}/system.prop\""));
    assert!(!post_fs.contains("/proc/cpuinfo"));
    let service = file(&module, "service.sh");
    assert!(service.contains("getprop sys.boot_completed"));
    assert!(service.contains("\"${MODDIR}/late.prop\""));
    assert!(!service.contains("system.prop"));
    assert!(!service.contains("android_id"));
    let apply = file(&module, "apply.sh");
    assert!(apply.contains("done < \"$1\""));
  }

  #[test]
  fn module_has_no_copied_reference_config_format() {
    let module = module_for("google-pixel-8-pro-2023");
    assert!(
      module
        .files
        .iter()
        .all(|(path, _)| !path.starts_with("config/"))
    );
    assert!(!file(&module, "post-fs-data.sh").contains("FILE_ENABLED"));
  }

  #[test]
  fn property_values_are_tell_free() {
    let module = module_for("samsung-galaxy-s24-ultra-2024");
    for line in file(&module, "system.prop").lines() {
      let (_, value) = line.split_once('=').unwrap();
      assert!(scan(value).is_none(), "{line}");
    }
  }

  #[test]
  fn archive_is_flashable_and_has_unique_entries() {
    let module = module_for("google-pixel-8-pro-2023");
    let bytes = zip_module(&module).unwrap();
    let mut archive = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
    let names: Vec<_> = (0..archive.len())
      .map(|index| {
        archive
          .by_index(index)
          .unwrap()
          .name()
          .unwrap()
          .into_owned()
      })
      .collect();
    let unique: HashSet<_> = names.iter().collect();
    assert_eq!(unique.len(), names.len());
    assert!(names.contains(&"module.prop".to_string()));
    assert!(names.contains(&"system.prop".to_string()));
    assert!(names.contains(&"late.prop".to_string()));
    assert_eq!(
      archive.by_name("apply.sh").unwrap().unix_mode(),
      Some(0o100755)
    );
    assert_eq!(
      archive.by_name("system.prop").unwrap().unix_mode(),
      Some(0o100644)
    );
    assert!(names.contains(&"META-INF/com/google/android/update-binary".to_string()));
  }

  #[test]
  fn every_catalog_persona_generates_a_clean_module() {
    for preset in crate::catalog::DEVICE_CATALOG.iter() {
      let profile = profile::generate(preset, 34, "arm64-v8a", &preset.id);
      let module = generate_module(&profile, "emufleet_device_profile");
      for line in file(&module, "system.prop").lines() {
        let (_, value) = line.split_once('=').unwrap();
        assert!(scan(value).is_none(), "{}: {line}", preset.id);
      }
    }
  }
}
