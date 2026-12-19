use crate::catalog::{DevicePreset, FormFactor};

#[derive(Debug, Clone, Copy)]
pub struct SensorSpec {
  pub name: &'static str,
  pub vendor: &'static str,
}

#[derive(Debug, Clone, Copy)]
pub struct SocFamily {
  pub platform: &'static str,
  pub board: &'static str,
  pub soc_manufacturer: &'static str,
  pub soc_model: &'static str,
  pub gpu_vendor: &'static str,
  pub gpu_renderer: &'static str,
  pub sensors: &'static [SensorSpec],
}

#[derive(Debug, Clone)]
pub struct Hardware {
  pub codename: String,
  pub product: String,
  pub soc: &'static SocFamily,
  pub battery_mah: u32,
  pub camera_count: u8,
  pub cpu_cores: u8,
  pub storage_gb: u16,
}

const PIXEL_SENSORS: &[SensorSpec] = &[
  SensorSpec {
    name: "BMI160 accelerometer",
    vendor: "Bosch",
  },
  SensorSpec {
    name: "BMI160 gyroscope",
    vendor: "Bosch",
  },
  SensorSpec {
    name: "AK09918 magnetometer",
    vendor: "AKM",
  },
  SensorSpec {
    name: "STK3X6X proximity sensor",
    vendor: "Sensortek",
  },
  SensorSpec {
    name: "STK3X6X light sensor",
    vendor: "Sensortek",
  },
  SensorSpec {
    name: "BMP390 pressure sensor",
    vendor: "Bosch",
  },
  SensorSpec {
    name: "Step Detector",
    vendor: "Google",
  },
  SensorSpec {
    name: "Step Counter",
    vendor: "Google",
  },
  SensorSpec {
    name: "Significant Motion Detector",
    vendor: "Google",
  },
  SensorSpec {
    name: "Gravity Sensor",
    vendor: "Google",
  },
  SensorSpec {
    name: "Linear Acceleration Sensor",
    vendor: "Google",
  },
  SensorSpec {
    name: "Rotation Vector Sensor",
    vendor: "Google",
  },
  SensorSpec {
    name: "Game Rotation Vector Sensor",
    vendor: "Google",
  },
  SensorSpec {
    name: "Orientation Sensor",
    vendor: "Google",
  },
];

const SAMSUNG_SENSORS: &[SensorSpec] = &[
  SensorSpec {
    name: "LSM6DSO Acceleration Sensor",
    vendor: "STMicroelectronics",
  },
  SensorSpec {
    name: "LSM6DSO Gyroscope Sensor",
    vendor: "STMicroelectronics",
  },
  SensorSpec {
    name: "AK09918C Magnetic Sensor",
    vendor: "AKM",
  },
  SensorSpec {
    name: "TMD4907 Proximity Sensor",
    vendor: "AMS",
  },
  SensorSpec {
    name: "TMD4907 Light Sensor",
    vendor: "AMS",
  },
  SensorSpec {
    name: "LPS22HH Barometer Sensor",
    vendor: "STMicroelectronics",
  },
  SensorSpec {
    name: "Step Detector Sensor",
    vendor: "Samsung Electronics",
  },
  SensorSpec {
    name: "Step Counter Sensor",
    vendor: "Samsung Electronics",
  },
  SensorSpec {
    name: "Significant Motion Sensor",
    vendor: "Samsung Electronics",
  },
  SensorSpec {
    name: "Gravity Sensor",
    vendor: "Samsung Electronics",
  },
  SensorSpec {
    name: "Linear Acceleration Sensor",
    vendor: "Samsung Electronics",
  },
  SensorSpec {
    name: "Rotation Vector Sensor",
    vendor: "Samsung Electronics",
  },
  SensorSpec {
    name: "Game Rotation Vector Sensor",
    vendor: "Samsung Electronics",
  },
];

const QUALCOMM_SENSORS: &[SensorSpec] = &[
  SensorSpec {
    name: "icm4x6xx Accelerometer",
    vendor: "InvenSense",
  },
  SensorSpec {
    name: "icm4x6xx Gyroscope",
    vendor: "InvenSense",
  },
  SensorSpec {
    name: "mmc56x3x Magnetometer",
    vendor: "MEMSIC",
  },
  SensorSpec {
    name: "tcs3701 Proximity",
    vendor: "AMS",
  },
  SensorSpec {
    name: "tcs3701 Ambient Light",
    vendor: "AMS",
  },
  SensorSpec {
    name: "icp101xx Pressure",
    vendor: "TDK",
  },
  SensorSpec {
    name: "Step Detector",
    vendor: "QTI",
  },
  SensorSpec {
    name: "Step Counter",
    vendor: "QTI",
  },
  SensorSpec {
    name: "Significant Motion",
    vendor: "QTI",
  },
  SensorSpec {
    name: "Gravity",
    vendor: "QTI",
  },
  SensorSpec {
    name: "Linear Acceleration",
    vendor: "QTI",
  },
  SensorSpec {
    name: "Rotation Vector",
    vendor: "QTI",
  },
  SensorSpec {
    name: "Game Rotation Vector",
    vendor: "QTI",
  },
];

const MEDIATEK_SENSORS: &[SensorSpec] = &[
  SensorSpec {
    name: "BMI270 Accelerometer",
    vendor: "Bosch",
  },
  SensorSpec {
    name: "BMI270 Gyroscope",
    vendor: "Bosch",
  },
  SensorSpec {
    name: "AK09918 Magnetometer",
    vendor: "AKM",
  },
  SensorSpec {
    name: "STK33910 Proximity",
    vendor: "Sensortek",
  },
  SensorSpec {
    name: "STK33910 Light",
    vendor: "Sensortek",
  },
  SensorSpec {
    name: "Step Detector",
    vendor: "MediaTek",
  },
  SensorSpec {
    name: "Step Counter",
    vendor: "MediaTek",
  },
  SensorSpec {
    name: "Gravity",
    vendor: "MediaTek",
  },
  SensorSpec {
    name: "Linear Acceleration",
    vendor: "MediaTek",
  },
  SensorSpec {
    name: "Rotation Vector",
    vendor: "MediaTek",
  },
];

const TENSOR_G1: SocFamily = SocFamily {
  platform: "gs101",
  board: "gs101",
  soc_manufacturer: "Google",
  soc_model: "Tensor",
  gpu_vendor: "ARM",
  gpu_renderer: "Mali-G78 MC20",
  sensors: PIXEL_SENSORS,
};
const TENSOR_G2: SocFamily = SocFamily {
  platform: "gs201",
  board: "gs201",
  soc_manufacturer: "Google",
  soc_model: "gs201",
  gpu_vendor: "ARM",
  gpu_renderer: "Mali-G710 MC10",
  sensors: PIXEL_SENSORS,
};
const TENSOR_G3: SocFamily = SocFamily {
  platform: "zuma",
  board: "zuma",
  soc_manufacturer: "Google",
  soc_model: "zuma",
  gpu_vendor: "ARM",
  gpu_renderer: "Mali-G715",
  sensors: PIXEL_SENSORS,
};
const TENSOR_G4: SocFamily = SocFamily {
  platform: "zumapro",
  board: "zumapro",
  soc_manufacturer: "Google",
  soc_model: "zumapro",
  gpu_vendor: "ARM",
  gpu_renderer: "Mali-G715",
  sensors: PIXEL_SENSORS,
};
const SD_8_GEN1: SocFamily = SocFamily {
  platform: "taro",
  board: "taro",
  soc_manufacturer: "QTI",
  soc_model: "SM8450",
  gpu_vendor: "Qualcomm",
  gpu_renderer: "Adreno (TM) 730",
  sensors: QUALCOMM_SENSORS,
};
const SD_8_GEN2: SocFamily = SocFamily {
  platform: "kalama",
  board: "kalama",
  soc_manufacturer: "QTI",
  soc_model: "SM8550",
  gpu_vendor: "Qualcomm",
  gpu_renderer: "Adreno (TM) 740",
  sensors: QUALCOMM_SENSORS,
};
const SD_8_GEN3: SocFamily = SocFamily {
  platform: "pineapple",
  board: "pineapple",
  soc_manufacturer: "QTI",
  soc_model: "SM8650",
  gpu_vendor: "Qualcomm",
  gpu_renderer: "Adreno (TM) 750",
  sensors: QUALCOMM_SENSORS,
};
const SD_8_ELITE: SocFamily = SocFamily {
  platform: "sun",
  board: "sun",
  soc_manufacturer: "QTI",
  soc_model: "SM8750",
  gpu_vendor: "Qualcomm",
  gpu_renderer: "Adreno (TM) 830",
  sensors: QUALCOMM_SENSORS,
};
const SD_888: SocFamily = SocFamily {
  platform: "lahaina",
  board: "lahaina",
  soc_manufacturer: "QTI",
  soc_model: "SM8350",
  gpu_vendor: "Qualcomm",
  gpu_renderer: "Adreno (TM) 660",
  sensors: QUALCOMM_SENSORS,
};
const SD_865: SocFamily = SocFamily {
  platform: "kona",
  board: "kona",
  soc_manufacturer: "QTI",
  soc_model: "SM8250",
  gpu_vendor: "Qualcomm",
  gpu_renderer: "Adreno (TM) 650",
  sensors: QUALCOMM_SENSORS,
};
const SD_855: SocFamily = SocFamily {
  platform: "msmnile",
  board: "msmnile",
  soc_manufacturer: "QTI",
  soc_model: "SM8150",
  gpu_vendor: "Qualcomm",
  gpu_renderer: "Adreno (TM) 640",
  sensors: QUALCOMM_SENSORS,
};
const SD_845: SocFamily = SocFamily {
  platform: "sdm845",
  board: "sdm845",
  soc_manufacturer: "QTI",
  soc_model: "SDM845",
  gpu_vendor: "Qualcomm",
  gpu_renderer: "Adreno (TM) 630",
  sensors: QUALCOMM_SENSORS,
};
const EXYNOS_2200: SocFamily = SocFamily {
  platform: "s5e9925",
  board: "s5e9925",
  soc_manufacturer: "Samsung",
  soc_model: "s5e9925",
  gpu_vendor: "Samsung",
  gpu_renderer: "Samsung Xclipse 920",
  sensors: SAMSUNG_SENSORS,
};
const EXYNOS_2400: SocFamily = SocFamily {
  platform: "s5e9945",
  board: "s5e9945",
  soc_manufacturer: "Samsung",
  soc_model: "s5e9945",
  gpu_vendor: "Samsung",
  gpu_renderer: "Samsung Xclipse 940",
  sensors: SAMSUNG_SENSORS,
};

const DIMENSITY_9000: SocFamily = SocFamily {
  platform: "mt6983",
  board: "mt6983",
  soc_manufacturer: "MediaTek",
  soc_model: "MT6983",
  gpu_vendor: "ARM",
  gpu_renderer: "Mali-G710 MC10",
  sensors: MEDIATEK_SENSORS,
};
const DIMENSITY_9200: SocFamily = SocFamily {
  platform: "mt6985",
  board: "mt6985",
  soc_manufacturer: "MediaTek",
  soc_model: "MT6985",
  gpu_vendor: "ARM",
  gpu_renderer: "Immortalis-G715",
  sensors: MEDIATEK_SENSORS,
};
const DIMENSITY_9300: SocFamily = SocFamily {
  platform: "mt6989",
  board: "mt6989",
  soc_manufacturer: "MediaTek",
  soc_model: "MT6989",
  gpu_vendor: "ARM",
  gpu_renderer: "Immortalis-G720",
  sensors: MEDIATEK_SENSORS,
};
const DIMENSITY_9400: SocFamily = SocFamily {
  platform: "mt6991",
  board: "mt6991",
  soc_manufacturer: "MediaTek",
  soc_model: "MT6991",
  gpu_vendor: "ARM",
  gpu_renderer: "Immortalis-G925",
  sensors: MEDIATEK_SENSORS,
};
const KIRIN_9000: SocFamily = SocFamily {
  platform: "kirin9000",
  board: "kirin9000",
  soc_manufacturer: "Hisilicon",
  soc_model: "Kirin 9000",
  gpu_vendor: "ARM",
  gpu_renderer: "Mali-G78 MP24",
  sensors: MEDIATEK_SENSORS,
};

fn curated(id: &str) -> Option<(&'static str, &'static SocFamily, u32, u8)> {
  Some(match id {
    "google-pixel-6-2021" => ("oriole", &TENSOR_G1, 4614, 3),
    "google-pixel-6-pro-2021" => ("raven", &TENSOR_G1, 5003, 4),
    "google-pixel-7-2022" => ("panther", &TENSOR_G2, 4355, 3),
    "google-pixel-7-pro-2022" => ("cheetah", &TENSOR_G2, 5000, 4),
    "google-pixel-8-2023" => ("shiba", &TENSOR_G3, 4575, 3),
    "google-pixel-8-pro-2023" => ("husky", &TENSOR_G3, 5050, 4),
    "google-pixel-fold-2023" => ("felix", &TENSOR_G2, 4821, 5),
    "google-pixel-9-2024" => ("tokay", &TENSOR_G4, 4700, 3),
    "google-pixel-9-pro-2024" => ("caiman", &TENSOR_G4, 4700, 4),
    "google-pixel-9-pro-xl-2024" => ("komodo", &TENSOR_G4, 5060, 4),
    "google-pixel-10-2025" => ("frankel", &TENSOR_G4, 4970, 3),
    "google-pixel-10-pro-2025" => ("blazer", &TENSOR_G4, 4870, 4),
    "google-pixel-10-pro-xl-2025" => ("mustang", &TENSOR_G4, 5200, 4),
    "samsung-galaxy-s22-ultra-2022" => ("b0q", &SD_8_GEN1, 5000, 5),
    "samsung-galaxy-s23-ultra-2023" => ("dm3q", &SD_8_GEN2, 5000, 5),
    "samsung-galaxy-s24-ultra-2024" => ("e3q", &SD_8_GEN3, 5000, 5),
    "samsung-galaxy-s25-ultra-2025" => ("pa3q", &SD_8_ELITE, 5000, 5),
    "samsung-galaxy-z-fold-5-2023" => ("q5q", &SD_8_GEN2, 4400, 6),
    "samsung-galaxy-z-flip-5-2023" => ("b5q", &SD_8_GEN2, 3700, 3),
    "oneplus-12-2024" => ("waffle", &SD_8_GEN3, 5400, 4),
    "oneplus-13-2025" => ("dodge", &SD_8_ELITE, 6000, 4),
    "xiaomi-14-2024" => ("houji", &SD_8_GEN3, 4610, 4),
    "xiaomi-14-pro-2024" => ("shennong", &SD_8_GEN3, 4880, 4),
    "xiaomi-14-ultra-2024" => ("aurora", &SD_8_GEN3, 5300, 5),
    _ => return None,
  })
}

fn qualcomm_for_year(year: u16) -> &'static SocFamily {
  match year {
    y if y >= 2025 => &SD_8_ELITE,
    2024 => &SD_8_GEN3,
    2023 => &SD_8_GEN2,
    2022 => &SD_8_GEN1,
    2021 => &SD_888,
    2020 => &SD_865,
    2019 => &SD_855,
    _ => &SD_845,
  }
}

fn mediatek_for_year(year: u16) -> &'static SocFamily {
  match year {
    y if y >= 2025 => &DIMENSITY_9400,
    2024 => &DIMENSITY_9300,
    2023 => &DIMENSITY_9200,
    _ => &DIMENSITY_9000,
  }
}

fn stable_hash(value: &str) -> u64 {
  value.bytes().fold(0xcbf29ce484222325, |hash, byte| {
    (hash ^ byte as u64).wrapping_mul(0x100000001b3)
  })
}

fn soc_for(preset: &DevicePreset) -> &'static SocFamily {
  match preset.brand {
    "google" => match preset.year {
      y if y >= 2024 => &TENSOR_G4,
      2023 => &TENSOR_G3,
      2022 => &TENSOR_G2,
      2021 => &TENSOR_G1,
      _ => &SD_845,
    },
    "samsung" => match preset.year {
      y if y >= 2024 => &EXYNOS_2400,
      2022 | 2023 => &EXYNOS_2200,
      2020 | 2021 => &SD_888,
      _ => &SD_855,
    },
    "huawei" => &KIRIN_9000,
    "honor" if preset.year <= 2020 => &KIRIN_9000,
    "oppo" | "vivo" | "iqoo" | "realme" | "xiaomi" | "redmi" | "poco"
      if stable_hash(&preset.id).is_multiple_of(2) =>
    {
      mediatek_for_year(preset.year)
    }
    "lenovo" if preset.form_factor == FormFactor::Tablet => mediatek_for_year(preset.year),
    _ => qualcomm_for_year(preset.year),
  }
}

fn fallback_codename(preset: &DevicePreset) -> String {
  format!("d{:08x}", stable_hash(&preset.id) as u32)
}

fn fallback_battery(preset: &DevicePreset) -> u32 {
  match preset.form_factor {
    FormFactor::Tablet => 8000 + (preset.height as u32 % 4) * 800,
    FormFactor::Foldable => 4400 + (preset.height as u32 % 4) * 100,
    FormFactor::Phone => 4000 + (preset.width as u32 % 12) * 90,
  }
}

fn storage_gb(preset: &DevicePreset) -> u16 {
  match (preset.form_factor, preset.ram_mb) {
    (FormFactor::Tablet | FormFactor::Foldable, ram) if ram >= 8192 => 512,
    (_, ram) if ram >= 12288 => 512,
    (_, ram) if ram >= 8192 => 256,
    (_, ram) if ram >= 6144 => 128,
    _ => 64,
  }
}

fn product_name(brand: &str, codename: &str) -> String {
  match brand {
    "samsung" => format!("{codename}xxx"),
    "xiaomi" | "poco" | "redmi" => format!("{codename}_global"),
    _ => codename.to_string(),
  }
}

pub fn resolve(preset: &DevicePreset) -> Hardware {
  let (codename, soc, battery_mah, camera_count) =
    if let Some((codename, soc, battery_mah, camera_count)) = curated(&preset.id) {
      (codename.to_string(), soc, battery_mah, camera_count)
    } else {
      let camera_count = match preset.form_factor {
        FormFactor::Tablet => 2,
        FormFactor::Foldable => 5,
        FormFactor::Phone => 3,
      };
      (
        fallback_codename(preset),
        soc_for(preset),
        fallback_battery(preset),
        camera_count,
      )
    };
  Hardware {
    product: product_name(preset.brand, &codename),
    codename,
    soc,
    battery_mah,
    camera_count,
    cpu_cores: 8,
    storage_gb: storage_gb(preset),
  }
}

#[cfg(test)]
const ARM64_FEATURES: &str = "fp asimd evtstrm aes pmull sha1 sha2 crc32 atomics fphp asimdhp cpuid asimdrdm jscvt fcma lrcpc dcpop sha3 sm3 sm4 asimddp sha512 sve asimdfhm dit uscat ilrcpc flagm ssbs sb paca pacg dcpodp sve2 sveaes svepmull svebitperm svesha3 svesm4 flagm2 frint svei8mm svebf16 i8mm bf16 dgh bti";

#[cfg(test)]
pub fn cpuinfo_text(hardware_name: &str) -> String {
  let parts = [
    "0xd05", "0xd05", "0xd05", "0xd05", "0xd41", "0xd41", "0xd44", "0xd44",
  ];
  let mut out = String::new();
  for (i, part) in parts.iter().enumerate() {
    out.push_str(&format!("processor\t: {i}\n"));
    out.push_str("BogoMIPS\t: 38.40\n");
    out.push_str(&format!("Features\t: {ARM64_FEATURES}\n"));
    out.push_str("CPU implementer\t: 0x41\n");
    out.push_str("CPU architecture: 8\n");
    out.push_str("CPU variant\t: 0x1\n");
    out.push_str(&format!("CPU part\t: {part}\n"));
    out.push_str("CPU revision\t: 0\n\n");
  }
  out.push_str(&format!("Hardware\t: {hardware_name}\n"));
  out
}

#[cfg(test)]
pub fn cpuinfo_hardware_name(soc_manufacturer: &str, soc_model: &str) -> String {
  match soc_manufacturer {
    "QTI" | "Qualcomm" => format!("Qualcomm Technologies, Inc {soc_model}"),
    "Google" => format!("Google {soc_model}"),
    _ => soc_model.to_string(),
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::catalog::find_preset;
  use std::collections::HashSet;

  #[test]
  fn pixel_8_pro_resolves_to_husky_tensor_g3() {
    let p = find_preset("google-pixel-8-pro-2023").expect("preset");
    let hw = resolve(&p);
    assert_eq!(hw.codename, "husky");
    assert_eq!(hw.soc.soc_manufacturer, "Google");
    assert_eq!(hw.soc.gpu_vendor, "ARM");
    assert!(hw.soc.gpu_renderer.contains("Mali"));
    assert_eq!(hw.camera_count, 4);
    assert_eq!(hw.product, "husky");
  }

  #[test]
  fn samsung_ultra_uses_snapdragon_adreno() {
    let p = find_preset("samsung-galaxy-s24-ultra-2024").expect("preset");
    let hw = resolve(&p);
    assert_eq!(hw.codename, "e3q");
    assert!(hw.soc.gpu_renderer.contains("Adreno"));
    assert_eq!(hw.product, "e3qxxx");
    assert_eq!(hw.camera_count, 5);
  }

  #[test]
  fn uncurated_device_still_gets_coherent_hardware() {
    let p = find_preset("sony-xperia-1-vi-2024")
      .or_else(|| Some(any_preset()))
      .unwrap();
    let hw = resolve(&p);
    assert!(!hw.codename.is_empty());
    assert!(hw.battery_mah >= 3500 && hw.battery_mah <= 12000);
    assert!(crate::fingerprint::emulator_tells::scan(&hw.codename).is_none());
    assert!(crate::fingerprint::emulator_tells::scan(hw.soc.gpu_renderer).is_none());
  }

  fn any_preset() -> DevicePreset {
    crate::catalog::DEVICE_CATALOG
      .first()
      .expect("catalog non-empty")
      .clone()
  }

  #[test]
  fn no_sensor_set_contains_goldfish_or_aosp_vendor() {
    for set in [
      PIXEL_SENSORS,
      SAMSUNG_SENSORS,
      QUALCOMM_SENSORS,
      MEDIATEK_SENSORS,
    ] {
      for s in set {
        assert!(
          crate::fingerprint::emulator_tells::scan(s.name).is_none(),
          "{}",
          s.name
        );
        assert!(
          crate::fingerprint::emulator_tells::scan(s.vendor).is_none(),
          "{}",
          s.vendor
        );
      }
    }
  }

  #[test]
  fn catalog_hardware_has_unique_stable_codenames() {
    let first: Vec<_> = crate::catalog::DEVICE_CATALOG.iter().map(resolve).collect();
    let second: Vec<_> = crate::catalog::DEVICE_CATALOG.iter().map(resolve).collect();
    assert_eq!(
      first.iter().map(|hw| &hw.codename).collect::<Vec<_>>(),
      second.iter().map(|hw| &hw.codename).collect::<Vec<_>>()
    );
    assert_eq!(
      first
        .iter()
        .map(|hw| &hw.codename)
        .collect::<HashSet<_>>()
        .len(),
      first.len()
    );
  }

  #[test]
  fn catalog_spans_multiple_soc_and_sensor_families() {
    let hardware: Vec<_> = crate::catalog::DEVICE_CATALOG.iter().map(resolve).collect();
    assert!(
      hardware
        .iter()
        .map(|hw| hw.soc.soc_model)
        .collect::<HashSet<_>>()
        .len()
        >= 10
    );
    assert!(
      hardware
        .iter()
        .map(|hw| hw.soc.sensors.as_ptr())
        .collect::<HashSet<_>>()
        .len()
        >= 4
    );
  }

  #[test]
  fn every_catalog_hardware_bundle_is_complete() {
    for preset in crate::catalog::DEVICE_CATALOG.iter() {
      let hw = resolve(preset);
      assert!(!hw.codename.is_empty(), "{}", preset.id);
      assert!(!hw.product.is_empty(), "{}", preset.id);
      assert!(hw.battery_mah >= 3500, "{}", preset.id);
      assert!(hw.camera_count >= 2, "{}", preset.id);
      assert_eq!(hw.cpu_cores, 8, "{}", preset.id);
      assert!(matches!(hw.storage_gb, 64 | 128 | 256 | 512));
      assert!(!hw.soc.sensors.is_empty(), "{}", preset.id);
      for value in [
        hw.codename.as_str(),
        hw.product.as_str(),
        hw.soc.platform,
        hw.soc.board,
        hw.soc.soc_manufacturer,
        hw.soc.soc_model,
        hw.soc.gpu_vendor,
        hw.soc.gpu_renderer,
      ] {
        assert!(
          crate::fingerprint::emulator_tells::scan(value).is_none(),
          "{}: {value}",
          preset.id
        );
      }
    }
  }
}
