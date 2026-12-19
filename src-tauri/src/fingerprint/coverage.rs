use super::profile::DeviceProfile;

pub const CLAIM_MANIFEST_VERSION: u16 = 3;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Layer {
  Prop,
  Hook,
  Image,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Precision {
  Exact,
  Partial,
  Unsupported,
}

pub struct Vector {
  pub signal: &'static str,
  pub source: &'static str,
  pub layer: Layer,
  pub precision: Precision,
  pub value: fn(&DeviceProfile) -> String,
}

fn vector(
  signal: &'static str,
  source: &'static str,
  layer: Layer,
  mut precision: Precision,
  value: fn(&DeviceProfile) -> String,
) -> Vector {
  let mut value = value;
  if layer == Layer::Hook
    || matches!(
      signal,
      "encryptionStatus"
        | "adbEnabled"
        | "developmentSettingsEnabled"
        | "httpProxy"
        | "transitionAnimationScale"
        | "windowAnimationScale"
        | "dataRoamingEnabled"
        | "accessibilityEnabled"
        | "rttCallingMode"
        | "touchExplorationEnabled"
        | "dateFormat"
        | "fontScaleKey"
        | "screenOffTimeout"
        | "textAutoReplaceEnable"
        | "textAutoPunctuate"
        | "time12Or24"
    )
  {
    precision = Precision::Unsupported;
    value = empty;
  }
  Vector {
    signal,
    source,
    layer,
    precision,
    value,
  }
}

fn empty(_: &DeviceProfile) -> String {
  String::new()
}

fn locale_language(profile: &DeviceProfile) -> String {
  profile
    .identifiers
    .locale
    .split('-')
    .next()
    .unwrap_or("en")
    .to_string()
}

fn operator_numeric(profile: &DeviceProfile) -> String {
  format!("{}{}", profile.identifiers.mcc, profile.identifiers.mnc)
}

pub fn vectors() -> Vec<Vector> {
  use Layer::{Hook, Image, Prop};
  use Precision::{Exact, Partial, Unsupported};

  vec![
    vector("manufacturerName", "Build.MANUFACTURER", Prop, Exact, |p| {
      p.manufacturer.clone()
    }),
    vector("modelName", "Build.MODEL", Prop, Exact, |p| p.model.clone()),
    vector(
      "totalRAM",
      "ActivityManager.MemoryInfo.totalMem",
      Image,
      Partial,
      |p| p.ram_mb.to_string(),
    ),
    vector(
      "totalInternalStorageSpace",
      "StatFs(dataDirectory)",
      Image,
      Partial,
      |p| p.storage_gb.to_string(),
    ),
    vector("cpuInfo", "/proc/cpuinfo", Prop, Partial, |p| {
      format!("{} {}", p.soc_manufacturer, p.soc_model)
    }),
    vector("sensors", "SensorManager.getSensorList", Hook, Exact, |p| {
      p.sensors
        .iter()
        .map(|(name, vendor)| format!("{name}|{vendor}"))
        .collect::<Vec<_>>()
        .join(",")
    }),
    vector(
      "inputDevices",
      "InputManager.getInputDevice",
      Hook,
      Partial,
      |p| format!("{} touchscreen", p.device),
    ),
    vector(
      "batteryHealth",
      "BatteryManager.EXTRA_HEALTH",
      Hook,
      Unsupported,
      empty,
    ),
    vector(
      "batteryFullCapacity",
      "PowerProfile.getBatteryCapacity",
      Hook,
      Exact,
      |p| p.battery_mah.to_string(),
    ),
    vector(
      "cameras",
      "Camera.getNumberOfCameras/getCameraInfo",
      Hook,
      Partial,
      |p| p.camera_count.to_string(),
    ),
    vector(
      "glesVersion",
      "DeviceConfigurationInfo.glEsVersion",
      Prop,
      Partial,
      |p| {
        if p.sdk_int >= 24 {
          "3.2".to_string()
        } else {
          "3.0".to_string()
        }
      },
    ),
    vector("abiType", "Build.SUPPORTED_ABIS[0]", Image, Exact, |p| {
      p.abilist.split(',').next().unwrap_or("").to_string()
    }),
    vector(
      "coresCount",
      "Runtime.availableProcessors",
      Image,
      Exact,
      |p| p.cpu_cores.to_string(),
    ),
    vector("fingerprint", "Build.FINGERPRINT", Prop, Exact, |p| {
      p.fingerprint.clone()
    }),
    vector(
      "androidVersion",
      "Build.VERSION.RELEASE",
      Prop,
      Exact,
      |p| p.release_version.clone(),
    ),
    vector("sdkVersion", "Build.VERSION.SDK_INT", Image, Exact, |p| {
      p.sdk_int.to_string()
    }),
    vector(
      "kernelVersion",
      "System.getProperty(os.version)",
      Hook,
      Partial,
      |p| p.kernel_version.clone(),
    ),
    vector(
      "codecsList",
      "MediaCodecList.getCodecInfos",
      Hook,
      Partial,
      |p| format!("hardware codecs for {}", p.soc_model),
    ),
    vector(
      "encryptionStatus",
      "DevicePolicyManager.getStorageEncryptionStatus",
      Prop,
      Exact,
      |_| "encrypted".to_string(),
    ),
    vector(
      "securityProviders",
      "Security.getProviders",
      Image,
      Unsupported,
      empty,
    ),
    vector(
      "adbEnabled",
      "Settings.Global.ADB_ENABLED",
      Prop,
      Exact,
      |_| "0".to_string(),
    ),
    vector(
      "developmentSettingsEnabled",
      "Settings.Global.DEVELOPMENT_SETTINGS_ENABLED",
      Prop,
      Exact,
      |_| "0".to_string(),
    ),
    vector(
      "httpProxy",
      "Settings.Global.HTTP_PROXY",
      Prop,
      Exact,
      empty,
    ),
    vector(
      "transitionAnimationScale",
      "Settings.Global.TRANSITION_ANIMATION_SCALE",
      Prop,
      Exact,
      |_| "1.0".to_string(),
    ),
    vector(
      "windowAnimationScale",
      "Settings.Global.WINDOW_ANIMATION_SCALE",
      Prop,
      Exact,
      |_| "1.0".to_string(),
    ),
    vector(
      "dataRoamingEnabled",
      "Settings.Global.DATA_ROAMING",
      Prop,
      Exact,
      |_| "0".to_string(),
    ),
    vector(
      "accessibilityEnabled",
      "Settings.Secure.ACCESSIBILITY_ENABLED",
      Prop,
      Exact,
      |_| "0".to_string(),
    ),
    vector(
      "defaultInputMethod",
      "Settings.Secure.DEFAULT_INPUT_METHOD",
      Image,
      Partial,
      |_| "com.google.android.inputmethod.latin".to_string(),
    ),
    vector(
      "rttCallingMode",
      "Settings.Secure.RTT_CALLING_MODE",
      Prop,
      Exact,
      |_| "0".to_string(),
    ),
    vector(
      "touchExplorationEnabled",
      "Settings.Secure.TOUCH_EXPLORATION_ENABLED",
      Prop,
      Exact,
      |_| "0".to_string(),
    ),
    vector(
      "alarmAlertPath",
      "Settings.System.ALARM_ALERT",
      Image,
      Partial,
      |_| "content://settings/system/alarm_alert".to_string(),
    ),
    vector(
      "dateFormat",
      "Settings.System.DATE_FORMAT",
      Prop,
      Exact,
      |p| {
        if p.identifiers.country_iso == "us" {
          "MM/dd/yyyy".to_string()
        } else {
          "dd/MM/yyyy".to_string()
        }
      },
    ),
    vector(
      "endButtonBehaviour",
      "Settings.System.END_BUTTON_BEHAVIOR",
      Prop,
      Unsupported,
      empty,
    ),
    vector(
      "fontScaleKey",
      "Resources.Configuration.fontScale",
      Prop,
      Exact,
      |_| "1.0".to_string(),
    ),
    vector(
      "screenOffTimeout",
      "Settings.System.SCREEN_OFF_TIMEOUT",
      Prop,
      Exact,
      |_| "300000".to_string(),
    ),
    vector(
      "textAutoReplaceEnable",
      "Settings.System.TEXT_AUTO_REPLACE",
      Prop,
      Exact,
      |_| "1".to_string(),
    ),
    vector(
      "textAutoPunctuate",
      "Settings.System.TEXT_AUTO_PUNCTUATE",
      Prop,
      Exact,
      |_| "1".to_string(),
    ),
    vector(
      "time12Or24",
      "Settings.System.TIME_12_24",
      Prop,
      Exact,
      |p| {
        if p.identifiers.country_iso == "us" {
          "12".to_string()
        } else {
          "24".to_string()
        }
      },
    ),
    vector(
      "isPinSecurityEnabled",
      "KeyguardManager.isDeviceSecure",
      Image,
      Unsupported,
      empty,
    ),
    vector(
      "fingerprintSensorStatus",
      "FingerprintManager",
      Image,
      Unsupported,
      empty,
    ),
    vector(
      "ringtoneSource",
      "RingtoneManager.getActualDefaultRingtoneUri",
      Image,
      Partial,
      |_| "content://settings/system/ringtone".to_string(),
    ),
    vector(
      "availableLocales",
      "Resources.getSystem.assets.locales",
      Image,
      Unsupported,
      empty,
    ),
    vector(
      "regionCountry",
      "Locale.getDefault.country",
      Prop,
      Exact,
      |p| p.identifiers.country_iso.to_ascii_uppercase(),
    ),
    vector(
      "defaultLanguage",
      "Locale.getDefault.language",
      Prop,
      Exact,
      locale_language,
    ),
    vector("timezone", "TimeZone.getDefault.id", Prop, Exact, |p| {
      p.identifiers.timezone.clone()
    }),
    vector(
      "installedApps",
      "PackageManager.getInstalledPackages",
      Image,
      Unsupported,
      empty,
    ),
    vector(
      "systemApps",
      "PackageManager.getInstalledPackages(system)",
      Image,
      Unsupported,
      empty,
    ),
    vector(
      "gsfId",
      "GSF gservices content provider",
      Hook,
      Exact,
      |p| p.identifiers.gsf_id.clone(),
    ),
    vector(
      "androidId",
      "Settings.Secure.ANDROID_ID",
      Hook,
      Unsupported,
      empty,
    ),
    vector(
      "mediaDrm",
      "Widevine PROPERTY_DEVICE_UNIQUE_ID",
      Hook,
      Exact,
      |p| p.identifiers.media_drm_id.clone(),
    ),
    vector("Build.BRAND", "Build.BRAND", Prop, Exact, |p| {
      p.brand.clone()
    }),
    vector("Build.DEVICE", "Build.DEVICE", Prop, Exact, |p| {
      p.device.clone()
    }),
    vector("Build.PRODUCT", "Build.PRODUCT", Prop, Exact, |p| {
      p.product.clone()
    }),
    vector("Build.ID", "Build.ID", Prop, Exact, |p| p.build_id.clone()),
    vector(
      "Build.INCREMENTAL",
      "Build.VERSION.INCREMENTAL",
      Prop,
      Exact,
      |p| p.build_incremental.clone(),
    ),
    vector(
      "Build.SECURITY_PATCH",
      "Build.VERSION.SECURITY_PATCH",
      Prop,
      Exact,
      |p| p.security_patch.clone(),
    ),
    vector("Build.SERIAL", "Build.getSerial", Prop, Partial, |p| {
      p.identifiers.serial.clone()
    }),
    vector("gpuVendor", "GLES GL_VENDOR", Hook, Exact, |p| {
      p.gpu_vendor.clone()
    }),
    vector("gpuRenderer", "GLES GL_RENDERER", Hook, Exact, |p| {
      p.gpu_renderer.clone()
    }),
    vector("imei", "TelephonyManager.getImei", Hook, Exact, |p| {
      p.identifiers.imei.clone()
    }),
    vector(
      "imsi",
      "TelephonyManager.getSubscriberId",
      Hook,
      Exact,
      |p| p.identifiers.imsi.clone(),
    ),
    vector(
      "iccid",
      "TelephonyManager.getSimSerialNumber",
      Hook,
      Exact,
      |p| p.identifiers.iccid.clone(),
    ),
    vector(
      "phoneNumber",
      "TelephonyManager.getLine1Number",
      Hook,
      Exact,
      |p| p.identifiers.phone_number.clone(),
    ),
    vector("wifiMac", "WifiInfo.getMacAddress", Hook, Exact, |p| {
      p.identifiers.wifi_mac.clone()
    }),
    vector(
      "bluetoothMac",
      "BluetoothAdapter.getAddress",
      Hook,
      Exact,
      |p| p.identifiers.bluetooth_mac.clone(),
    ),
    vector("gaid", "AdvertisingIdClient", Hook, Exact, |p| {
      p.identifiers.gaid.clone()
    }),
    vector(
      "carrierName",
      "TelephonyManager.getNetworkOperatorName",
      Prop,
      Partial,
      |p| p.identifiers.carrier.clone(),
    ),
    vector(
      "operatorNumeric",
      "TelephonyManager.getNetworkOperator",
      Prop,
      Partial,
      operator_numeric,
    ),
    vector(
      "displayDensity",
      "DisplayMetrics.densityDpi",
      Image,
      Exact,
      |p| p.density.to_string(),
    ),
  ]
}

pub fn layer_counts() -> (usize, usize, usize) {
  vectors()
    .into_iter()
    .fold((0, 0, 0), |(prop, hook, image), vector| {
      match vector.layer {
        Layer::Prop => (prop + 1, hook, image),
        Layer::Hook => (prop, hook + 1, image),
        Layer::Image => (prop, hook, image + 1),
      }
    })
}

pub fn precision_counts() -> (usize, usize, usize) {
  vectors().into_iter().fold(
    (0, 0, 0),
    |(exact, partial, unsupported), vector| match vector.precision {
      Precision::Exact => (exact + 1, partial, unsupported),
      Precision::Partial => (exact, partial + 1, unsupported),
      Precision::Unsupported => (exact, partial, unsupported + 1),
    },
  )
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::catalog::find_preset;
  use crate::fingerprint::emulator_tells::scan;
  use crate::fingerprint::profile;
  use std::collections::HashSet;

  fn pixel_profile() -> DeviceProfile {
    let preset = find_preset("google-pixel-8-pro-2023").unwrap();
    profile::generate(&preset, 34, "arm64-v8a", "coverage")
  }

  #[test]
  fn manifest_is_versioned_and_signal_names_are_unique() {
    assert_eq!(CLAIM_MANIFEST_VERSION, 3);
    let vectors = vectors();
    let unique: HashSet<_> = vectors.iter().map(|vector| vector.signal).collect();
    assert_eq!(unique.len(), vectors.len());
    assert_eq!(vectors.len(), 69);
    assert_eq!(layer_counts(), (35, 19, 15));
    assert_eq!(precision_counts(), (17, 10, 42));
  }

  #[test]
  fn exact_and_partial_claims_have_expected_values() {
    let profile = pixel_profile();
    for vector in vectors() {
      let value = (vector.value)(&profile);
      if vector.precision != Precision::Unsupported {
        if value.is_empty() {
          assert_eq!(vector.signal, "httpProxy");
        }
        assert!(scan(&value).is_none(), "{}: {value}", vector.signal);
      }
    }
  }

  #[test]
  fn unsupported_surfaces_make_no_claim() {
    let profile = pixel_profile();
    for vector in vectors()
      .into_iter()
      .filter(|vector| vector.precision == Precision::Unsupported)
    {
      assert!((vector.value)(&profile).is_empty(), "{}", vector.signal);
    }
  }

  #[test]
  fn image_abi_reports_x86_without_hiding_it() {
    let preset = find_preset("google-pixel-8-pro-2023").unwrap();
    let profile = profile::generate(&preset, 34, "x86_64", "coverage");
    let vector = vectors()
      .into_iter()
      .find(|vector| vector.signal == "abiType")
      .unwrap();
    assert!(crate::fingerprint::emulator_tells::abi_is_tell(&(vector
      .value)(
      &profile
    )));
  }

  #[test]
  fn all_delivery_and_precision_categories_are_present() {
    let (prop, hook, image) = layer_counts();
    assert!(prop >= 20);
    assert!(hook >= 15);
    assert!(image >= 10);
    let (exact, partial, unsupported) = precision_counts();
    assert!(exact >= 15);
    assert!(partial >= 5);
    assert!(unsupported >= 5);
    assert_eq!(prop + hook + image, exact + partial + unsupported);
  }

  #[test]
  fn every_vector_has_a_source() {
    for vector in vectors() {
      assert!(!vector.signal.is_empty());
      assert!(!vector.source.is_empty());
    }
  }
}
