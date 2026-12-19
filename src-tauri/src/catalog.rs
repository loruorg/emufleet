use serde::Serialize;
use std::sync::LazyLock;

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum FormFactor {
  Phone,
  Tablet,
  Foldable,
}

#[derive(Debug, Clone, Serialize)]
pub struct DevicePreset {
  pub id: String,
  pub brand: &'static str,
  pub display_name: String,
  /// Year the device was released. Used to disambiguate IDs.
  pub year: u16,
  /// Device id understood by `avdmanager create avd --device`.
  /// Many newer flagships fall back to a closely-matching Pixel since avdmanager
  /// only ships a limited device list — config.ini is overridden afterwards so
  /// dimensions match the preset regardless of the avd_device_id used.
  pub avd_device_id: &'static str,
  pub width: u16,
  pub height: u16,
  pub density: u16,
  pub ram_mb: u16,
  pub form_factor: FormFactor,
  /// True when dimensions come from manufacturer spec sheets. False when they're
  /// inherited from the avd_device_id template (best-effort fallback).
  pub verified_dims: bool,
}

// Template specs per avd_device_id. Sources:
// - Pixel specs: https://en.wikipedia.org/wiki/Pixel_(smartphone)
// - Android default device definitions in avdmanager
// Used as fallback for devices that map onto a Pixel "shell" but where we don't
// have hand-curated specs.
fn template_dims(avd_id: &str) -> (u16, u16, u16, u16) {
  match avd_id {
    "pixel_2" => (1080, 1920, 420, 4096),
    "pixel_2_xl" => (1440, 2880, 538, 4096),
    "pixel_3" => (1080, 2160, 440, 4096),
    "pixel_3_xl" => (1440, 2960, 522, 4096),
    "pixel_4" => (1080, 2280, 444, 4096),
    "pixel_4_xl" => (1440, 3040, 537, 6144),
    "pixel_5" => (1080, 2340, 440, 4096),
    "pixel_6" => (1080, 2400, 411, 4096),
    "pixel_6_pro" => (1440, 3120, 512, 6144),
    "pixel_7" => (1080, 2400, 416, 4096),
    "pixel_7_pro" => (1440, 3120, 512, 6144),
    "pixel_8" => (1080, 2400, 428, 4096),
    "pixel_8_pro" => (1344, 2992, 489, 6144),
    "pixel_9" => (1080, 2424, 422, 4096),
    "pixel_9_pro" => (1280, 2856, 495, 6144),
    "pixel_9_pro_xl" => (1344, 2992, 486, 6144),
    "pixel_fold" => (2208, 1840, 380, 6144),
    "pixel_tablet" => (2560, 1600, 276, 6144),
    "pixel_c" => (2560, 1800, 308, 4096),
    _ => (1080, 2400, 420, 4096),
  }
}

// Verified hand-curated dimensions for popular flagships whose real specs
// differ noticeably from their avd_device_id template. Lookup key is the
// generated id (kebab-case display + year).
// Source: manufacturer spec sheets / GSMArena.
fn verified_override(id: &str) -> Option<(u16, u16, u16, u16)> {
  Some(match id {
    "samsung-galaxy-s22-ultra-2022" => (1440, 3088, 500, 8192),
    "samsung-galaxy-s23-ultra-2023" => (1440, 3088, 500, 8192),
    "samsung-galaxy-s24-ultra-2024" => (1440, 3120, 505, 8192),
    "samsung-galaxy-s25-ultra-2025" => (1440, 3120, 505, 12288),
    "samsung-galaxy-z-fold-5-2023" => (1812, 2176, 374, 12288),
    "oneplus-12-2024" => (1440, 3168, 510, 8192),
    "xiaomi-14-pro-2024" => (1440, 3200, 522, 8192),
    "xiaomi-14-ultra-2024" => (1440, 3200, 522, 12288),
    _ => return None,
  })
}

// Raw catalog entries.
// Each row is (display_name, year, brand, avd_device_id, FormFactor).
// IDs are derived deterministically from `kebab(display_name) + "-" + year`.
// iOS entries are intentionally excluded — Android emulator cannot run them.
// HarmonyOS/FireOS entries map onto their Android base (Pixel templates).
type RawEntry = (&'static str, u16, &'static str, &'static str, FormFactor);

const RAW_CATALOG: &[RawEntry] = &[
  // Samsung Galaxy S / Note
  (
    "Samsung Galaxy S26 Ultra",
    2026,
    "samsung",
    "pixel_9_pro_xl",
    FormFactor::Phone,
  ),
  (
    "Samsung Galaxy S26+",
    2026,
    "samsung",
    "pixel_9_pro",
    FormFactor::Phone,
  ),
  (
    "Samsung Galaxy S26",
    2026,
    "samsung",
    "pixel_8",
    FormFactor::Phone,
  ),
  (
    "Samsung Galaxy S25 Ultra",
    2025,
    "samsung",
    "pixel_9_pro_xl",
    FormFactor::Phone,
  ),
  (
    "Samsung Galaxy S25+",
    2025,
    "samsung",
    "pixel_9_pro",
    FormFactor::Phone,
  ),
  (
    "Samsung Galaxy S25 Edge",
    2025,
    "samsung",
    "pixel_9_pro",
    FormFactor::Phone,
  ),
  (
    "Samsung Galaxy S25 FE",
    2025,
    "samsung",
    "pixel_8",
    FormFactor::Phone,
  ),
  (
    "Samsung Galaxy S25",
    2025,
    "samsung",
    "pixel_8",
    FormFactor::Phone,
  ),
  (
    "Samsung Galaxy S24 Ultra",
    2024,
    "samsung",
    "pixel_9_pro_xl",
    FormFactor::Phone,
  ),
  (
    "Samsung Galaxy S24+",
    2024,
    "samsung",
    "pixel_9_pro",
    FormFactor::Phone,
  ),
  (
    "Samsung Galaxy S24",
    2024,
    "samsung",
    "pixel_8",
    FormFactor::Phone,
  ),
  (
    "Samsung Galaxy S23 Ultra",
    2023,
    "samsung",
    "pixel_8_pro",
    FormFactor::Phone,
  ),
  (
    "Samsung Galaxy S23+",
    2023,
    "samsung",
    "pixel_8_pro",
    FormFactor::Phone,
  ),
  (
    "Samsung Galaxy S23",
    2023,
    "samsung",
    "pixel_8",
    FormFactor::Phone,
  ),
  (
    "Samsung Galaxy S22 Ultra",
    2022,
    "samsung",
    "pixel_7_pro",
    FormFactor::Phone,
  ),
  (
    "Samsung Galaxy S22+",
    2022,
    "samsung",
    "pixel_7_pro",
    FormFactor::Phone,
  ),
  (
    "Samsung Galaxy S22",
    2022,
    "samsung",
    "pixel_7",
    FormFactor::Phone,
  ),
  (
    "Samsung Galaxy S21 Ultra",
    2021,
    "samsung",
    "pixel_6_pro",
    FormFactor::Phone,
  ),
  (
    "Samsung Galaxy S21+",
    2021,
    "samsung",
    "pixel_6_pro",
    FormFactor::Phone,
  ),
  (
    "Samsung Galaxy S21",
    2021,
    "samsung",
    "pixel_6",
    FormFactor::Phone,
  ),
  (
    "Samsung Galaxy S20 Ultra",
    2020,
    "samsung",
    "pixel_6_pro",
    FormFactor::Phone,
  ),
  (
    "Samsung Galaxy S20+",
    2020,
    "samsung",
    "pixel_6_pro",
    FormFactor::Phone,
  ),
  (
    "Samsung Galaxy S20",
    2020,
    "samsung",
    "pixel_6",
    FormFactor::Phone,
  ),
  (
    "Samsung Galaxy S10+",
    2019,
    "samsung",
    "pixel_4_xl",
    FormFactor::Phone,
  ),
  (
    "Samsung Galaxy S10",
    2019,
    "samsung",
    "pixel_4",
    FormFactor::Phone,
  ),
  (
    "Samsung Galaxy S9+",
    2018,
    "samsung",
    "pixel_3_xl",
    FormFactor::Phone,
  ),
  (
    "Samsung Galaxy S9",
    2018,
    "samsung",
    "pixel_3",
    FormFactor::Phone,
  ),
  (
    "Samsung Galaxy S8+",
    2017,
    "samsung",
    "pixel_2_xl",
    FormFactor::Phone,
  ),
  (
    "Samsung Galaxy S8",
    2017,
    "samsung",
    "pixel_2",
    FormFactor::Phone,
  ),
  // Samsung Galaxy A
  (
    "Samsung Galaxy A57",
    2026,
    "samsung",
    "pixel_7",
    FormFactor::Phone,
  ),
  (
    "Samsung Galaxy A56",
    2025,
    "samsung",
    "pixel_7",
    FormFactor::Phone,
  ),
  (
    "Samsung Galaxy A55",
    2024,
    "samsung",
    "pixel_7",
    FormFactor::Phone,
  ),
  (
    "Samsung Galaxy A54",
    2023,
    "samsung",
    "pixel_7",
    FormFactor::Phone,
  ),
  (
    "Samsung Galaxy A53",
    2022,
    "samsung",
    "pixel_6",
    FormFactor::Phone,
  ),
  (
    "Samsung Galaxy A52",
    2021,
    "samsung",
    "pixel_6",
    FormFactor::Phone,
  ),
  (
    "Samsung Galaxy A51",
    2020,
    "samsung",
    "pixel_5",
    FormFactor::Phone,
  ),
  (
    "Samsung Galaxy A17",
    2026,
    "samsung",
    "pixel_6",
    FormFactor::Phone,
  ),
  (
    "Samsung Galaxy A16",
    2025,
    "samsung",
    "pixel_6",
    FormFactor::Phone,
  ),
  (
    "Samsung Galaxy A15",
    2024,
    "samsung",
    "pixel_6",
    FormFactor::Phone,
  ),
  (
    "Samsung Galaxy A14",
    2023,
    "samsung",
    "pixel_5",
    FormFactor::Phone,
  ),
  (
    "Samsung Galaxy A13",
    2022,
    "samsung",
    "pixel_5",
    FormFactor::Phone,
  ),
  // Samsung Galaxy Z
  (
    "Samsung Galaxy Z Fold 7",
    2025,
    "samsung",
    "pixel_fold",
    FormFactor::Foldable,
  ),
  (
    "Samsung Galaxy Z Flip 7",
    2025,
    "samsung",
    "pixel_fold",
    FormFactor::Foldable,
  ),
  (
    "Samsung Galaxy Z Fold 6",
    2024,
    "samsung",
    "pixel_fold",
    FormFactor::Foldable,
  ),
  (
    "Samsung Galaxy Z Flip 6",
    2024,
    "samsung",
    "pixel_fold",
    FormFactor::Foldable,
  ),
  (
    "Samsung Galaxy Z Fold 5",
    2023,
    "samsung",
    "pixel_fold",
    FormFactor::Foldable,
  ),
  (
    "Samsung Galaxy Z Flip 5",
    2023,
    "samsung",
    "pixel_fold",
    FormFactor::Foldable,
  ),
  // Samsung Tab
  (
    "Samsung Galaxy Tab S9 Ultra",
    2023,
    "samsung",
    "pixel_tablet",
    FormFactor::Tablet,
  ),
  (
    "Samsung Galaxy Tab S9",
    2023,
    "samsung",
    "pixel_tablet",
    FormFactor::Tablet,
  ),
  (
    "Samsung Galaxy Tab S8 Ultra",
    2022,
    "samsung",
    "pixel_tablet",
    FormFactor::Tablet,
  ),
  (
    "Samsung Galaxy Tab S8",
    2022,
    "samsung",
    "pixel_tablet",
    FormFactor::Tablet,
  ),
  (
    "Samsung Galaxy Tab S7+",
    2020,
    "samsung",
    "pixel_c",
    FormFactor::Tablet,
  ),
  (
    "Samsung Galaxy Tab S7",
    2020,
    "samsung",
    "pixel_c",
    FormFactor::Tablet,
  ),
  (
    "Samsung Galaxy Tab S6",
    2019,
    "samsung",
    "pixel_c",
    FormFactor::Tablet,
  ),
  (
    "Samsung Galaxy Tab S4",
    2018,
    "samsung",
    "pixel_c",
    FormFactor::Tablet,
  ),
  (
    "Samsung Galaxy Tab S3",
    2017,
    "samsung",
    "pixel_c",
    FormFactor::Tablet,
  ),
  // Google Pixel
  (
    "Google Pixel 10 Pro XL",
    2025,
    "google",
    "pixel_9_pro_xl",
    FormFactor::Phone,
  ),
  (
    "Google Pixel 10 Pro",
    2025,
    "google",
    "pixel_9_pro",
    FormFactor::Phone,
  ),
  (
    "Google Pixel 10",
    2025,
    "google",
    "pixel_9",
    FormFactor::Phone,
  ),
  (
    "Google Pixel 9 Pro XL",
    2024,
    "google",
    "pixel_9_pro_xl",
    FormFactor::Phone,
  ),
  (
    "Google Pixel 9 Pro",
    2024,
    "google",
    "pixel_9_pro",
    FormFactor::Phone,
  ),
  (
    "Google Pixel 9",
    2024,
    "google",
    "pixel_9",
    FormFactor::Phone,
  ),
  (
    "Google Pixel Fold",
    2023,
    "google",
    "pixel_fold",
    FormFactor::Foldable,
  ),
  (
    "Google Pixel 8 Pro",
    2023,
    "google",
    "pixel_8_pro",
    FormFactor::Phone,
  ),
  (
    "Google Pixel 8",
    2023,
    "google",
    "pixel_8",
    FormFactor::Phone,
  ),
  (
    "Google Pixel 7 Pro",
    2022,
    "google",
    "pixel_7_pro",
    FormFactor::Phone,
  ),
  (
    "Google Pixel 7",
    2022,
    "google",
    "pixel_7",
    FormFactor::Phone,
  ),
  (
    "Google Pixel 6 Pro",
    2021,
    "google",
    "pixel_6_pro",
    FormFactor::Phone,
  ),
  (
    "Google Pixel 6",
    2021,
    "google",
    "pixel_6",
    FormFactor::Phone,
  ),
  (
    "Google Pixel 5",
    2020,
    "google",
    "pixel_5",
    FormFactor::Phone,
  ),
  (
    "Google Pixel 4 XL",
    2019,
    "google",
    "pixel_4_xl",
    FormFactor::Phone,
  ),
  (
    "Google Pixel 4",
    2019,
    "google",
    "pixel_4",
    FormFactor::Phone,
  ),
  (
    "Google Pixel 3 XL",
    2018,
    "google",
    "pixel_3_xl",
    FormFactor::Phone,
  ),
  (
    "Google Pixel 3",
    2018,
    "google",
    "pixel_3",
    FormFactor::Phone,
  ),
  (
    "Google Pixel 2 XL",
    2017,
    "google",
    "pixel_2_xl",
    FormFactor::Phone,
  ),
  (
    "Google Pixel 2",
    2017,
    "google",
    "pixel_2",
    FormFactor::Phone,
  ),
  (
    "Google Pixel Tablet",
    2023,
    "google",
    "pixel_tablet",
    FormFactor::Tablet,
  ),
  // OnePlus
  (
    "OnePlus 15R",
    2026,
    "oneplus",
    "pixel_9_pro",
    FormFactor::Phone,
  ),
  (
    "OnePlus 15",
    2026,
    "oneplus",
    "pixel_9_pro_xl",
    FormFactor::Phone,
  ),
  (
    "OnePlus 14",
    2026,
    "oneplus",
    "pixel_9_pro_xl",
    FormFactor::Phone,
  ),
  (
    "OnePlus 13",
    2025,
    "oneplus",
    "pixel_9_pro_xl",
    FormFactor::Phone,
  ),
  (
    "OnePlus 12",
    2024,
    "oneplus",
    "pixel_9_pro_xl",
    FormFactor::Phone,
  ),
  (
    "OnePlus Open",
    2023,
    "oneplus",
    "pixel_fold",
    FormFactor::Foldable,
  ),
  (
    "OnePlus 11",
    2023,
    "oneplus",
    "pixel_8_pro",
    FormFactor::Phone,
  ),
  (
    "OnePlus 10 Pro",
    2022,
    "oneplus",
    "pixel_7_pro",
    FormFactor::Phone,
  ),
  (
    "OnePlus 9 Pro",
    2021,
    "oneplus",
    "pixel_6_pro",
    FormFactor::Phone,
  ),
  (
    "OnePlus 8 Pro",
    2020,
    "oneplus",
    "pixel_6_pro",
    FormFactor::Phone,
  ),
  (
    "OnePlus 7 Pro",
    2019,
    "oneplus",
    "pixel_4_xl",
    FormFactor::Phone,
  ),
  ("OnePlus 6", 2018, "oneplus", "pixel_3", FormFactor::Phone),
  ("OnePlus 5", 2017, "oneplus", "pixel_2", FormFactor::Phone),
  (
    "OnePlus Pad",
    2023,
    "oneplus",
    "pixel_tablet",
    FormFactor::Tablet,
  ),
  // Motorola
  (
    "Motorola Razr Fold",
    2026,
    "motorola",
    "pixel_fold",
    FormFactor::Foldable,
  ),
  (
    "Motorola Edge 50 Ultra",
    2024,
    "motorola",
    "pixel_9_pro_xl",
    FormFactor::Phone,
  ),
  (
    "Motorola Edge 50 Pro",
    2024,
    "motorola",
    "pixel_8_pro",
    FormFactor::Phone,
  ),
  (
    "Motorola Razr Plus",
    2023,
    "motorola",
    "pixel_fold",
    FormFactor::Foldable,
  ),
  (
    "Motorola Edge Plus",
    2022,
    "motorola",
    "pixel_7_pro",
    FormFactor::Phone,
  ),
  (
    "Motorola Edge Plus 2020",
    2020,
    "motorola",
    "pixel_6_pro",
    FormFactor::Phone,
  ),
  (
    "Motorola Moto Z4",
    2019,
    "motorola",
    "pixel_4",
    FormFactor::Phone,
  ),
  (
    "Motorola Moto Z3",
    2018,
    "motorola",
    "pixel_3",
    FormFactor::Phone,
  ),
  (
    "Motorola Moto Z2 Force",
    2017,
    "motorola",
    "pixel_2",
    FormFactor::Phone,
  ),
  // Xiaomi
  (
    "Xiaomi 14 Ultra",
    2024,
    "xiaomi",
    "pixel_9_pro_xl",
    FormFactor::Phone,
  ),
  (
    "Xiaomi 14 Pro",
    2024,
    "xiaomi",
    "pixel_8_pro",
    FormFactor::Phone,
  ),
  ("Xiaomi 14", 2024, "xiaomi", "pixel_8", FormFactor::Phone),
  (
    "Xiaomi 13 Pro",
    2023,
    "xiaomi",
    "pixel_8_pro",
    FormFactor::Phone,
  ),
  (
    "Xiaomi 12 Pro",
    2022,
    "xiaomi",
    "pixel_7_pro",
    FormFactor::Phone,
  ),
  (
    "Xiaomi Mi 11 Ultra",
    2021,
    "xiaomi",
    "pixel_6_pro",
    FormFactor::Phone,
  ),
  (
    "Xiaomi Mi 10 Pro",
    2020,
    "xiaomi",
    "pixel_6_pro",
    FormFactor::Phone,
  ),
  ("Xiaomi Mi 9", 2019, "xiaomi", "pixel_4", FormFactor::Phone),
  ("Xiaomi Mi 8", 2018, "xiaomi", "pixel_3", FormFactor::Phone),
  ("Xiaomi Mi 6", 2017, "xiaomi", "pixel_2", FormFactor::Phone),
  (
    "Xiaomi Pad 6",
    2023,
    "xiaomi",
    "pixel_tablet",
    FormFactor::Tablet,
  ),
  (
    "Xiaomi Pad 5",
    2021,
    "xiaomi",
    "pixel_tablet",
    FormFactor::Tablet,
  ),
  // Sony
  (
    "Sony Xperia 1 VI",
    2024,
    "sony",
    "pixel_9_pro_xl",
    FormFactor::Phone,
  ),
  (
    "Sony Xperia 1 V",
    2023,
    "sony",
    "pixel_9_pro_xl",
    FormFactor::Phone,
  ),
  (
    "Sony Xperia 1 IV",
    2022,
    "sony",
    "pixel_7_pro",
    FormFactor::Phone,
  ),
  (
    "Sony Xperia 1 III",
    2021,
    "sony",
    "pixel_6_pro",
    FormFactor::Phone,
  ),
  (
    "Sony Xperia 1 II",
    2020,
    "sony",
    "pixel_6_pro",
    FormFactor::Phone,
  ),
  (
    "Sony Xperia 1",
    2019,
    "sony",
    "pixel_4_xl",
    FormFactor::Phone,
  ),
  (
    "Sony Xperia XZ3",
    2018,
    "sony",
    "pixel_3_xl",
    FormFactor::Phone,
  ),
  (
    "Sony Xperia XZ Premium",
    2017,
    "sony",
    "pixel_2_xl",
    FormFactor::Phone,
  ),
  // LG
  ("LG G8 ThinQ", 2019, "lg", "pixel_4", FormFactor::Phone),
  ("LG G7 ThinQ", 2018, "lg", "pixel_3", FormFactor::Phone),
  ("LG G6", 2017, "lg", "pixel_2", FormFactor::Phone),
  ("LG V60 ThinQ", 2020, "lg", "pixel_6_pro", FormFactor::Phone),
  ("LG V50 ThinQ", 2019, "lg", "pixel_4_xl", FormFactor::Phone),
  ("LG V40 ThinQ", 2018, "lg", "pixel_3_xl", FormFactor::Phone),
  ("LG V30", 2017, "lg", "pixel_2_xl", FormFactor::Phone),
  ("LG Wing", 2020, "lg", "pixel_fold", FormFactor::Foldable),
  ("LG Velvet", 2020, "lg", "pixel_6_pro", FormFactor::Phone),
  // HTC
  ("HTC U24 Pro", 2024, "htc", "pixel_8_pro", FormFactor::Phone),
  ("HTC U23 Pro", 2023, "htc", "pixel_8_pro", FormFactor::Phone),
  ("HTC U20 5G", 2020, "htc", "pixel_6_pro", FormFactor::Phone),
  ("HTC U12 Plus", 2018, "htc", "pixel_3_xl", FormFactor::Phone),
  ("HTC U11", 2017, "htc", "pixel_2_xl", FormFactor::Phone),
  (
    "HTC Desire 22 Pro",
    2022,
    "htc",
    "pixel_7_pro",
    FormFactor::Phone,
  ),
  // Nokia
  ("Nokia 110 4G", 2024, "nokia", "pixel_2", FormFactor::Phone),
  ("Nokia 215 4G", 2024, "nokia", "pixel_2", FormFactor::Phone),
  ("Nokia 225 4G", 2024, "nokia", "pixel_2", FormFactor::Phone),
  ("Nokia 235 4G", 2024, "nokia", "pixel_2", FormFactor::Phone),
  ("Nokia 3210 4G", 2024, "nokia", "pixel_2", FormFactor::Phone),
  (
    "Nokia XR21",
    2023,
    "nokia",
    "pixel_8_pro",
    FormFactor::Phone,
  ),
  ("Nokia X30", 2022, "nokia", "pixel_7_pro", FormFactor::Phone),
  ("Nokia G60", 2022, "nokia", "pixel_7", FormFactor::Phone),
  (
    "Nokia XR20",
    2021,
    "nokia",
    "pixel_6_pro",
    FormFactor::Phone,
  ),
  (
    "Nokia 8.3 5G",
    2020,
    "nokia",
    "pixel_6_pro",
    FormFactor::Phone,
  ),
  (
    "Nokia 9 PureView",
    2019,
    "nokia",
    "pixel_4_xl",
    FormFactor::Phone,
  ),
  (
    "Nokia 8 Sirocco",
    2018,
    "nokia",
    "pixel_3_xl",
    FormFactor::Phone,
  ),
  ("Nokia 8", 2017, "nokia", "pixel_2_xl", FormFactor::Phone),
  (
    "Nokia 7 Plus",
    2018,
    "nokia",
    "pixel_3_xl",
    FormFactor::Phone,
  ),
  // ASUS
  (
    "ASUS ROG Phone 9 Pro",
    2024,
    "asus",
    "pixel_9_pro_xl",
    FormFactor::Phone,
  ),
  (
    "ASUS ROG Phone 9",
    2024,
    "asus",
    "pixel_9_pro_xl",
    FormFactor::Phone,
  ),
  (
    "ASUS ROG Phone 8 Pro",
    2024,
    "asus",
    "pixel_9_pro_xl",
    FormFactor::Phone,
  ),
  (
    "ASUS ROG Phone 7 Ultimate",
    2023,
    "asus",
    "pixel_8_pro",
    FormFactor::Phone,
  ),
  (
    "ASUS ROG Phone 6 Pro",
    2022,
    "asus",
    "pixel_7_pro",
    FormFactor::Phone,
  ),
  (
    "ASUS ROG Phone 5",
    2021,
    "asus",
    "pixel_6_pro",
    FormFactor::Phone,
  ),
  (
    "ASUS ROG Phone 3",
    2020,
    "asus",
    "pixel_6_pro",
    FormFactor::Phone,
  ),
  (
    "ASUS ROG Phone II",
    2019,
    "asus",
    "pixel_4_xl",
    FormFactor::Phone,
  ),
  (
    "ASUS ROG Phone",
    2018,
    "asus",
    "pixel_3_xl",
    FormFactor::Phone,
  ),
  (
    "ASUS Zenfone 11 Ultra",
    2024,
    "asus",
    "pixel_9_pro_xl",
    FormFactor::Phone,
  ),
  (
    "ASUS Zenfone 10",
    2023,
    "asus",
    "pixel_8",
    FormFactor::Phone,
  ),
  ("ASUS Zenfone 9", 2022, "asus", "pixel_7", FormFactor::Phone),
  ("ASUS Zenfone 8", 2021, "asus", "pixel_6", FormFactor::Phone),
  (
    "ASUS Zenfone 7 Pro",
    2020,
    "asus",
    "pixel_6_pro",
    FormFactor::Phone,
  ),
  ("ASUS Zenfone 6", 2019, "asus", "pixel_4", FormFactor::Phone),
  (
    "ASUS Zenfone 5Z",
    2018,
    "asus",
    "pixel_3",
    FormFactor::Phone,
  ),
  (
    "ASUS Zenfone AR",
    2017,
    "asus",
    "pixel_2_xl",
    FormFactor::Phone,
  ),
  // Lenovo
  (
    "Lenovo Tab Extreme",
    2023,
    "lenovo",
    "pixel_tablet",
    FormFactor::Tablet,
  ),
  (
    "Lenovo Legion Y700",
    2023,
    "lenovo",
    "pixel_tablet",
    FormFactor::Tablet,
  ),
  (
    "Lenovo Tab P12 Pro",
    2021,
    "lenovo",
    "pixel_tablet",
    FormFactor::Tablet,
  ),
  (
    "Lenovo Tab P11 Pro Gen 2",
    2022,
    "lenovo",
    "pixel_tablet",
    FormFactor::Tablet,
  ),
  (
    "Lenovo Yoga Tab 13",
    2021,
    "lenovo",
    "pixel_tablet",
    FormFactor::Tablet,
  ),
  (
    "Lenovo Legion Phone Duel 2",
    2021,
    "lenovo",
    "pixel_6_pro",
    FormFactor::Phone,
  ),
  (
    "Lenovo Legion Phone Duel",
    2020,
    "lenovo",
    "pixel_6_pro",
    FormFactor::Phone,
  ),
  (
    "Lenovo Z6 Pro",
    2019,
    "lenovo",
    "pixel_4_xl",
    FormFactor::Phone,
  ),
  (
    "Lenovo Z5 Pro",
    2018,
    "lenovo",
    "pixel_3_xl",
    FormFactor::Phone,
  ),
  // Microsoft / Razer / Essential
  (
    "Microsoft Surface Duo 2",
    2021,
    "microsoft",
    "pixel_fold",
    FormFactor::Foldable,
  ),
  (
    "Microsoft Surface Duo",
    2020,
    "microsoft",
    "pixel_fold",
    FormFactor::Foldable,
  ),
  (
    "Razer Phone 2",
    2018,
    "razer",
    "pixel_3_xl",
    FormFactor::Phone,
  ),
  (
    "Razer Phone",
    2017,
    "razer",
    "pixel_2_xl",
    FormFactor::Phone,
  ),
  (
    "Essential PH-1",
    2017,
    "essential",
    "pixel_2",
    FormFactor::Phone,
  ),
  // Honor
  (
    "Honor Magic6 Pro",
    2024,
    "honor",
    "pixel_9_pro_xl",
    FormFactor::Phone,
  ),
  (
    "Honor Magic5 Pro",
    2023,
    "honor",
    "pixel_8_pro",
    FormFactor::Phone,
  ),
  (
    "Honor Magic4 Pro",
    2022,
    "honor",
    "pixel_7_pro",
    FormFactor::Phone,
  ),
  (
    "Honor Magic3 Pro",
    2021,
    "honor",
    "pixel_6_pro",
    FormFactor::Phone,
  ),
  (
    "Honor Magic V2",
    2023,
    "honor",
    "pixel_fold",
    FormFactor::Foldable,
  ),
  (
    "Honor Magic Vs",
    2022,
    "honor",
    "pixel_fold",
    FormFactor::Foldable,
  ),
  ("Honor 50", 2021, "honor", "pixel_6", FormFactor::Phone),
  (
    "Honor 20 Pro",
    2019,
    "honor",
    "pixel_4_xl",
    FormFactor::Phone,
  ),
  ("Honor 10", 2018, "honor", "pixel_3", FormFactor::Phone),
  ("Honor 9", 2017, "honor", "pixel_2", FormFactor::Phone),
  // Oppo
  (
    "Oppo Find X7 Ultra",
    2024,
    "oppo",
    "pixel_9_pro_xl",
    FormFactor::Phone,
  ),
  (
    "Oppo Find X6 Pro",
    2023,
    "oppo",
    "pixel_8_pro",
    FormFactor::Phone,
  ),
  (
    "Oppo Find X5 Pro",
    2022,
    "oppo",
    "pixel_7_pro",
    FormFactor::Phone,
  ),
  (
    "Oppo Find X3 Pro",
    2021,
    "oppo",
    "pixel_6_pro",
    FormFactor::Phone,
  ),
  (
    "Oppo Find X2 Pro",
    2020,
    "oppo",
    "pixel_6_pro",
    FormFactor::Phone,
  ),
  ("Oppo Find X", 2018, "oppo", "pixel_3_xl", FormFactor::Phone),
  (
    "Oppo Find N3",
    2023,
    "oppo",
    "pixel_fold",
    FormFactor::Foldable,
  ),
  (
    "Oppo Find N2",
    2022,
    "oppo",
    "pixel_fold",
    FormFactor::Foldable,
  ),
  (
    "Oppo Find N",
    2021,
    "oppo",
    "pixel_fold",
    FormFactor::Foldable,
  ),
  (
    "Oppo Reno 11 Pro",
    2024,
    "oppo",
    "pixel_8_pro",
    FormFactor::Phone,
  ),
  (
    "Oppo Reno 10 Pro",
    2023,
    "oppo",
    "pixel_8_pro",
    FormFactor::Phone,
  ),
  // Vivo
  (
    "Vivo X100 Pro",
    2023,
    "vivo",
    "pixel_8_pro",
    FormFactor::Phone,
  ),
  (
    "Vivo X90 Pro",
    2022,
    "vivo",
    "pixel_7_pro",
    FormFactor::Phone,
  ),
  (
    "Vivo X80 Pro",
    2022,
    "vivo",
    "pixel_7_pro",
    FormFactor::Phone,
  ),
  (
    "Vivo X70 Pro Plus",
    2021,
    "vivo",
    "pixel_6_pro",
    FormFactor::Phone,
  ),
  (
    "Vivo X60 Pro Plus",
    2021,
    "vivo",
    "pixel_6_pro",
    FormFactor::Phone,
  ),
  (
    "Vivo X50 Pro",
    2020,
    "vivo",
    "pixel_6_pro",
    FormFactor::Phone,
  ),
  ("Vivo NEX 3", 2019, "vivo", "pixel_4_xl", FormFactor::Phone),
  ("Vivo NEX", 2018, "vivo", "pixel_3_xl", FormFactor::Phone),
  (
    "Vivo X Fold3 Pro",
    2024,
    "vivo",
    "pixel_fold",
    FormFactor::Foldable,
  ),
  (
    "Vivo X Fold2",
    2023,
    "vivo",
    "pixel_fold",
    FormFactor::Foldable,
  ),
  // Realme
  (
    "Realme GT5 Pro",
    2023,
    "realme",
    "pixel_8_pro",
    FormFactor::Phone,
  ),
  ("Realme GT3", 2023, "realme", "pixel_8", FormFactor::Phone),
  (
    "Realme GT2 Pro",
    2022,
    "realme",
    "pixel_7_pro",
    FormFactor::Phone,
  ),
  ("Realme GT", 2021, "realme", "pixel_6", FormFactor::Phone),
  (
    "Realme X50 Pro",
    2020,
    "realme",
    "pixel_6_pro",
    FormFactor::Phone,
  ),
  (
    "Realme X2 Pro",
    2019,
    "realme",
    "pixel_4_xl",
    FormFactor::Phone,
  ),
  // ZTE / Nubia
  (
    "ZTE Axon 40 Ultra",
    2022,
    "zte",
    "pixel_7_pro",
    FormFactor::Phone,
  ),
  (
    "ZTE Axon 30 Ultra",
    2021,
    "zte",
    "pixel_6_pro",
    FormFactor::Phone,
  ),
  (
    "ZTE Axon 20 5G",
    2020,
    "zte",
    "pixel_6_pro",
    FormFactor::Phone,
  ),
  (
    "ZTE Axon 10 Pro",
    2019,
    "zte",
    "pixel_4_xl",
    FormFactor::Phone,
  ),
  (
    "ZTE Axon 9 Pro",
    2018,
    "zte",
    "pixel_3_xl",
    FormFactor::Phone,
  ),
  (
    "ZTE Axon M",
    2017,
    "zte",
    "pixel_fold",
    FormFactor::Foldable,
  ),
  (
    "Nubia Z60 Ultra",
    2023,
    "nubia",
    "pixel_8_pro",
    FormFactor::Phone,
  ),
  (
    "Nubia Z50 Ultra",
    2023,
    "nubia",
    "pixel_8_pro",
    FormFactor::Phone,
  ),
  (
    "Nubia Z40 Pro",
    2022,
    "nubia",
    "pixel_7_pro",
    FormFactor::Phone,
  ),
  (
    "Nubia Red Magic 9 Pro",
    2023,
    "nubia",
    "pixel_8_pro",
    FormFactor::Phone,
  ),
  (
    "Nubia Red Magic 8 Pro",
    2022,
    "nubia",
    "pixel_7_pro",
    FormFactor::Phone,
  ),
  (
    "Nubia Red Magic 7",
    2022,
    "nubia",
    "pixel_7_pro",
    FormFactor::Phone,
  ),
  // POCO
  (
    "POCO F6 Pro",
    2024,
    "poco",
    "pixel_9_pro_xl",
    FormFactor::Phone,
  ),
  (
    "POCO F5 Pro",
    2023,
    "poco",
    "pixel_8_pro",
    FormFactor::Phone,
  ),
  ("POCO F4 GT", 2022, "poco", "pixel_7_pro", FormFactor::Phone),
  ("POCO F3", 2021, "poco", "pixel_6_pro", FormFactor::Phone),
  (
    "POCO F2 Pro",
    2020,
    "poco",
    "pixel_6_pro",
    FormFactor::Phone,
  ),
  ("POCO F1", 2018, "poco", "pixel_3_xl", FormFactor::Phone),
  (
    "POCO X6 Pro",
    2024,
    "poco",
    "pixel_8_pro",
    FormFactor::Phone,
  ),
  // Nothing
  (
    "Nothing Phone 2a",
    2024,
    "nothing",
    "pixel_8",
    FormFactor::Phone,
  ),
  (
    "Nothing Phone 2",
    2023,
    "nothing",
    "pixel_8_pro",
    FormFactor::Phone,
  ),
  (
    "Nothing Phone 1",
    2022,
    "nothing",
    "pixel_7",
    FormFactor::Phone,
  ),
  // TCL / BLU / Fairphone
  ("TCL 40 NXTPAPER", 2023, "tcl", "pixel_8", FormFactor::Phone),
  ("TCL 30 Pro", 2022, "tcl", "pixel_7_pro", FormFactor::Phone),
  (
    "TCL 20 Pro 5G",
    2021,
    "tcl",
    "pixel_6_pro",
    FormFactor::Phone,
  ),
  ("TCL 10 Pro", 2020, "tcl", "pixel_6_pro", FormFactor::Phone),
  ("BLU Bold N3", 2023, "blu", "pixel_8_pro", FormFactor::Phone),
  ("BLU Bold N2", 2022, "blu", "pixel_7_pro", FormFactor::Phone),
  ("BLU G91 Pro", 2021, "blu", "pixel_6_pro", FormFactor::Phone),
  ("BLU G90 Pro", 2020, "blu", "pixel_6_pro", FormFactor::Phone),
  (
    "BLU Vivo XI Plus",
    2018,
    "blu",
    "pixel_3_xl",
    FormFactor::Phone,
  ),
  (
    "Fairphone 5",
    2023,
    "fairphone",
    "pixel_8",
    FormFactor::Phone,
  ),
  (
    "Fairphone 4",
    2021,
    "fairphone",
    "pixel_6",
    FormFactor::Phone,
  ),
  (
    "Fairphone 3",
    2019,
    "fairphone",
    "pixel_4",
    FormFactor::Phone,
  ),
  // Black Shark / Tecno / Infinix / Itel
  (
    "Black Shark 5 Pro",
    2022,
    "black-shark",
    "pixel_7_pro",
    FormFactor::Phone,
  ),
  (
    "Black Shark 4 Pro",
    2021,
    "black-shark",
    "pixel_6_pro",
    FormFactor::Phone,
  ),
  (
    "Black Shark 3 Pro",
    2020,
    "black-shark",
    "pixel_6_pro",
    FormFactor::Phone,
  ),
  (
    "Black Shark 2 Pro",
    2019,
    "black-shark",
    "pixel_4_xl",
    FormFactor::Phone,
  ),
  (
    "Black Shark Helo",
    2018,
    "black-shark",
    "pixel_3_xl",
    FormFactor::Phone,
  ),
  (
    "Tecno Phantom V Fold",
    2023,
    "tecno",
    "pixel_fold",
    FormFactor::Foldable,
  ),
  (
    "Tecno Phantom X2 Pro",
    2022,
    "tecno",
    "pixel_7_pro",
    FormFactor::Phone,
  ),
  (
    "Tecno Phantom X",
    2021,
    "tecno",
    "pixel_6_pro",
    FormFactor::Phone,
  ),
  (
    "Tecno Camon 20 Premier",
    2023,
    "tecno",
    "pixel_8_pro",
    FormFactor::Phone,
  ),
  (
    "Infinix Zero Ultra",
    2022,
    "infinix",
    "pixel_7_pro",
    FormFactor::Phone,
  ),
  (
    "Infinix Zero X Pro",
    2021,
    "infinix",
    "pixel_6_pro",
    FormFactor::Phone,
  ),
  (
    "Infinix Zero 8",
    2020,
    "infinix",
    "pixel_6_pro",
    FormFactor::Phone,
  ),
  (
    "Infinix Note 30 VIP",
    2023,
    "infinix",
    "pixel_8_pro",
    FormFactor::Phone,
  ),
  (
    "Itel S23 Plus",
    2023,
    "itel",
    "pixel_8_pro",
    FormFactor::Phone,
  ),
  ("Itel S18", 2022, "itel", "pixel_7", FormFactor::Phone),
  // Sharp / Kyocera / Cat
  (
    "Sharp Aquos R8 Pro",
    2023,
    "sharp",
    "pixel_8_pro",
    FormFactor::Phone,
  ),
  (
    "Sharp Aquos R7",
    2022,
    "sharp",
    "pixel_7_pro",
    FormFactor::Phone,
  ),
  (
    "Sharp Aquos R6",
    2021,
    "sharp",
    "pixel_6_pro",
    FormFactor::Phone,
  ),
  (
    "Sharp Aquos R5G",
    2020,
    "sharp",
    "pixel_6_pro",
    FormFactor::Phone,
  ),
  (
    "Kyocera DuraForce PRO 3",
    2023,
    "kyocera",
    "pixel_8",
    FormFactor::Phone,
  ),
  (
    "Kyocera DuraForce Ultra 5G",
    2021,
    "kyocera",
    "pixel_6_pro",
    FormFactor::Phone,
  ),
  (
    "Kyocera DuraForce PRO 2",
    2018,
    "kyocera",
    "pixel_3",
    FormFactor::Phone,
  ),
  ("Cat S75", 2023, "cat", "pixel_8_pro", FormFactor::Phone),
  ("Cat S62 Pro", 2020, "cat", "pixel_6_pro", FormFactor::Phone),
  ("Cat S61", 2018, "cat", "pixel_3_xl", FormFactor::Phone),
  ("Cat S60", 2016, "cat", "pixel_2", FormFactor::Phone),
  // Blackview / Ulefone / Doogee / Oukitel / Umidigi
  (
    "Blackview BV9300",
    2023,
    "blackview",
    "pixel_8_pro",
    FormFactor::Phone,
  ),
  (
    "Blackview BV8800",
    2022,
    "blackview",
    "pixel_7_pro",
    FormFactor::Phone,
  ),
  (
    "Blackview BV9900 Pro",
    2019,
    "blackview",
    "pixel_4_xl",
    FormFactor::Phone,
  ),
  (
    "Ulefone Armor 23 Ultra",
    2023,
    "ulefone",
    "pixel_8_pro",
    FormFactor::Phone,
  ),
  (
    "Ulefone Armor 21",
    2023,
    "ulefone",
    "pixel_8",
    FormFactor::Phone,
  ),
  (
    "Ulefone Armor 11",
    2021,
    "ulefone",
    "pixel_6_pro",
    FormFactor::Phone,
  ),
  (
    "Doogee V30 Pro",
    2023,
    "doogee",
    "pixel_8_pro",
    FormFactor::Phone,
  ),
  (
    "Doogee V20",
    2022,
    "doogee",
    "pixel_7_pro",
    FormFactor::Phone,
  ),
  (
    "Doogee S96 Pro",
    2020,
    "doogee",
    "pixel_6_pro",
    FormFactor::Phone,
  ),
  (
    "Oukitel WP30 Pro",
    2023,
    "oukitel",
    "pixel_8_pro",
    FormFactor::Phone,
  ),
  (
    "Oukitel WP21",
    2022,
    "oukitel",
    "pixel_7_pro",
    FormFactor::Phone,
  ),
  (
    "Oukitel WP10",
    2020,
    "oukitel",
    "pixel_6_pro",
    FormFactor::Phone,
  ),
  (
    "Umidigi A15 Pro",
    2023,
    "umidigi",
    "pixel_8_pro",
    FormFactor::Phone,
  ),
  (
    "Umidigi Bison 2 Pro",
    2022,
    "umidigi",
    "pixel_7_pro",
    FormFactor::Phone,
  ),
  (
    "Umidigi S5 Pro",
    2020,
    "umidigi",
    "pixel_6_pro",
    FormFactor::Phone,
  ),
  // Alcatel / Panasonic / Wiko / Micromax / Lava
  ("Alcatel 3X", 2020, "alcatel", "pixel_6", FormFactor::Phone),
  (
    "Alcatel 5V",
    2018,
    "alcatel",
    "pixel_3_xl",
    FormFactor::Phone,
  ),
  (
    "Alcatel Idol 5",
    2017,
    "alcatel",
    "pixel_2",
    FormFactor::Phone,
  ),
  (
    "Panasonic Eluga X1 Pro",
    2018,
    "panasonic",
    "pixel_3_xl",
    FormFactor::Phone,
  ),
  (
    "Panasonic Eluga Ray 700",
    2017,
    "panasonic",
    "pixel_2_xl",
    FormFactor::Phone,
  ),
  ("Wiko 10", 2022, "wiko", "pixel_7", FormFactor::Phone),
  (
    "Wiko View5 Plus",
    2020,
    "wiko",
    "pixel_6_pro",
    FormFactor::Phone,
  ),
  (
    "Wiko View3 Pro",
    2019,
    "wiko",
    "pixel_4_xl",
    FormFactor::Phone,
  ),
  (
    "Micromax In Note 2",
    2022,
    "micromax",
    "pixel_7_pro",
    FormFactor::Phone,
  ),
  (
    "Micromax In Note 1",
    2020,
    "micromax",
    "pixel_6_pro",
    FormFactor::Phone,
  ),
  (
    "Lava Agni 2",
    2023,
    "lava",
    "pixel_8_pro",
    FormFactor::Phone,
  ),
  ("Lava Agni", 2021, "lava", "pixel_6_pro", FormFactor::Phone),
  ("Lava Z6", 2021, "lava", "pixel_6_pro", FormFactor::Phone),
  // RED / Planet / Palm / Meizu
  (
    "RED Hydrogen One",
    2018,
    "red",
    "pixel_3_xl",
    FormFactor::Phone,
  ),
  (
    "Planet Computers Astro Slide",
    2022,
    "planet",
    "pixel_7",
    FormFactor::Phone,
  ),
  (
    "Planet Computers Cosmo Communicator",
    2019,
    "planet",
    "pixel_4",
    FormFactor::Phone,
  ),
  (
    "Planet Computers Gemini",
    2018,
    "planet",
    "pixel_3",
    FormFactor::Phone,
  ),
  ("Palm Phone", 2018, "palm", "pixel_3", FormFactor::Phone),
  (
    "Meizu 21 Pro",
    2024,
    "meizu",
    "pixel_9_pro_xl",
    FormFactor::Phone,
  ),
  (
    "Meizu 20 Pro",
    2023,
    "meizu",
    "pixel_8_pro",
    FormFactor::Phone,
  ),
  (
    "Meizu 18 Pro",
    2021,
    "meizu",
    "pixel_6_pro",
    FormFactor::Phone,
  ),
  (
    "Meizu 17 Pro",
    2020,
    "meizu",
    "pixel_6_pro",
    FormFactor::Phone,
  ),
  (
    "Meizu 16s Pro",
    2019,
    "meizu",
    "pixel_4_xl",
    FormFactor::Phone,
  ),
  ("Meizu 15", 2018, "meizu", "pixel_3_xl", FormFactor::Phone),
  (
    "Meizu Pro 7",
    2017,
    "meizu",
    "pixel_2_xl",
    FormFactor::Phone,
  ),
  // iQOO
  (
    "iQOO 12 Pro",
    2023,
    "iqoo",
    "pixel_8_pro",
    FormFactor::Phone,
  ),
  (
    "iQOO 11 Pro",
    2022,
    "iqoo",
    "pixel_7_pro",
    FormFactor::Phone,
  ),
  ("iQOO 9 Pro", 2022, "iqoo", "pixel_7_pro", FormFactor::Phone),
  ("iQOO 8 Pro", 2021, "iqoo", "pixel_6_pro", FormFactor::Phone),
  ("iQOO 7", 2021, "iqoo", "pixel_6_pro", FormFactor::Phone),
  ("iQOO 3", 2020, "iqoo", "pixel_6_pro", FormFactor::Phone),
  // AGM / Yota / Gionee / Karbonn / F(x)tec
  (
    "AGM G2 Guardian",
    2023,
    "agm",
    "pixel_8_pro",
    FormFactor::Phone,
  ),
  (
    "AGM Glory Pro",
    2021,
    "agm",
    "pixel_6_pro",
    FormFactor::Phone,
  ),
  ("AGM X3", 2018, "agm", "pixel_3_xl", FormFactor::Phone),
  (
    "Yota YotaPhone 3",
    2017,
    "yota",
    "pixel_2_xl",
    FormFactor::Phone,
  ),
  (
    "Gionee M30",
    2020,
    "gionee",
    "pixel_6_pro",
    FormFactor::Phone,
  ),
  ("Gionee M7", 2017, "gionee", "pixel_2_xl", FormFactor::Phone),
  (
    "Karbonn Titanium S9",
    2018,
    "karbonn",
    "pixel_3_xl",
    FormFactor::Phone,
  ),
  (
    "Karbonn A40 Indian",
    2017,
    "karbonn",
    "pixel_2",
    FormFactor::Phone,
  ),
  ("Fxtec Pro1 X", 2022, "fxtec", "pixel_7", FormFactor::Phone),
  ("Fxtec Pro1", 2019, "fxtec", "pixel_4", FormFactor::Phone),
  // Huawei
  (
    "Huawei MatePad Pro 13.2",
    2023,
    "huawei",
    "pixel_tablet",
    FormFactor::Tablet,
  ),
  (
    "Huawei MatePad Pro 11",
    2022,
    "huawei",
    "pixel_tablet",
    FormFactor::Tablet,
  ),
  (
    "Huawei MatePad Air",
    2023,
    "huawei",
    "pixel_tablet",
    FormFactor::Tablet,
  ),
  (
    "Huawei MatePad 11.5",
    2023,
    "huawei",
    "pixel_tablet",
    FormFactor::Tablet,
  ),
  (
    "Huawei Pura 70 Ultra",
    2024,
    "huawei",
    "pixel_9_pro_xl",
    FormFactor::Phone,
  ),
  (
    "Huawei P60 Pro",
    2023,
    "huawei",
    "pixel_8_pro",
    FormFactor::Phone,
  ),
  (
    "Huawei P50 Pro",
    2021,
    "huawei",
    "pixel_6_pro",
    FormFactor::Phone,
  ),
  (
    "Huawei P40 Pro",
    2020,
    "huawei",
    "pixel_6_pro",
    FormFactor::Phone,
  ),
  (
    "Huawei P30 Pro",
    2019,
    "huawei",
    "pixel_4_xl",
    FormFactor::Phone,
  ),
  (
    "Huawei P20 Pro",
    2018,
    "huawei",
    "pixel_3_xl",
    FormFactor::Phone,
  ),
  ("Huawei P10", 2017, "huawei", "pixel_2", FormFactor::Phone),
  (
    "Huawei Mate 60 Pro",
    2023,
    "huawei",
    "pixel_8_pro",
    FormFactor::Phone,
  ),
  (
    "Huawei Mate 50 Pro",
    2022,
    "huawei",
    "pixel_7_pro",
    FormFactor::Phone,
  ),
  (
    "Huawei Mate 40 Pro",
    2020,
    "huawei",
    "pixel_6_pro",
    FormFactor::Phone,
  ),
  (
    "Huawei Mate 30 Pro",
    2019,
    "huawei",
    "pixel_4_xl",
    FormFactor::Phone,
  ),
  (
    "Huawei Mate 20 Pro",
    2018,
    "huawei",
    "pixel_3_xl",
    FormFactor::Phone,
  ),
  (
    "Huawei Mate 10 Pro",
    2017,
    "huawei",
    "pixel_2_xl",
    FormFactor::Phone,
  ),
  (
    "Huawei Mate X3",
    2023,
    "huawei",
    "pixel_fold",
    FormFactor::Foldable,
  ),
  (
    "Huawei Mate X2",
    2021,
    "huawei",
    "pixel_fold",
    FormFactor::Foldable,
  ),
  (
    "Huawei Mate Xs",
    2020,
    "huawei",
    "pixel_fold",
    FormFactor::Foldable,
  ),
  (
    "Huawei Mate X",
    2019,
    "huawei",
    "pixel_fold",
    FormFactor::Foldable,
  ),
  // Amazon Fire
  (
    "Amazon Fire Max 11",
    2023,
    "amazon",
    "pixel_tablet",
    FormFactor::Tablet,
  ),
  (
    "Amazon Fire HD 10",
    2023,
    "amazon",
    "pixel_tablet",
    FormFactor::Tablet,
  ),
  (
    "Amazon Fire HD 10 Plus",
    2021,
    "amazon",
    "pixel_tablet",
    FormFactor::Tablet,
  ),
  (
    "Amazon Fire HD 8",
    2022,
    "amazon",
    "pixel_tablet",
    FormFactor::Tablet,
  ),
  (
    "Amazon Fire HD 8 Plus",
    2022,
    "amazon",
    "pixel_tablet",
    FormFactor::Tablet,
  ),
  (
    "Amazon Fire 7",
    2022,
    "amazon",
    "pixel_c",
    FormFactor::Tablet,
  ),
];

/// Convert a display name to a kebab-case slug. Non-alphanumeric run collapses
/// to a single dash; leading/trailing dashes stripped; lowercased.
/// `+` becomes `-plus` so "Samsung Galaxy S26+" and "Samsung Galaxy S26" don't collide.
fn slugify(name: &str) -> String {
  let mut out = String::with_capacity(name.len());
  let mut prev_dash = true;
  for ch in name.chars() {
    if ch.is_ascii_alphanumeric() {
      out.push(ch.to_ascii_lowercase());
      prev_dash = false;
    } else if ch == '+' {
      if !prev_dash {
        out.push('-');
      }
      out.push_str("plus");
      prev_dash = false;
    } else if !prev_dash {
      out.push('-');
      prev_dash = true;
    }
  }
  while out.ends_with('-') {
    out.pop();
  }
  out
}

pub static DEVICE_CATALOG: LazyLock<Vec<DevicePreset>> = LazyLock::new(|| {
  RAW_CATALOG
    .iter()
    .map(|&(name, year, brand, avd, form_factor)| {
      let id = format!("{}-{year}", slugify(name));
      let (w, h, d, ram) = verified_override(&id).unwrap_or_else(|| template_dims(avd));
      let verified_dims = verified_override(&id).is_some();
      DevicePreset {
        display_name: format!("{name} ({year})"),
        id,
        brand,
        year,
        avd_device_id: avd,
        width: w,
        height: h,
        density: d,
        ram_mb: ram,
        form_factor,
        verified_dims,
      }
    })
    .collect()
});

pub fn find_preset(id: &str) -> Option<DevicePreset> {
  DEVICE_CATALOG.iter().find(|p| p.id == id).cloned()
}

#[cfg(test)]
mod tests {
  use super::*;
  use std::collections::HashSet;

  #[test]
  fn catalog_is_non_empty() {
    assert!(
      DEVICE_CATALOG.len() >= 250,
      "expected at least 250 presets, got {}",
      DEVICE_CATALOG.len()
    );
  }

  #[test]
  fn all_ids_are_unique() {
    let mut seen = HashSet::new();
    for preset in DEVICE_CATALOG.iter() {
      assert!(
        seen.insert(preset.id.clone()),
        "duplicate id: {}",
        preset.id
      );
    }
  }

  #[test]
  fn all_dimensions_are_plausible() {
    for preset in DEVICE_CATALOG.iter() {
      assert!(
        (540..=4000).contains(&preset.width),
        "{}: width {} out of plausible range",
        preset.id,
        preset.width
      );
      assert!(
        (960..=4000).contains(&preset.height),
        "{}: height {} out of plausible range",
        preset.id,
        preset.height
      );
      assert!(
        (100..=700).contains(&preset.density),
        "{}: density {} out of plausible range",
        preset.id,
        preset.density
      );
      assert!(
        (1024..=16384).contains(&preset.ram_mb),
        "{}: ram_mb {} out of plausible range",
        preset.id,
        preset.ram_mb
      );
    }
  }

  #[test]
  fn all_brands_are_lowercase_kebab() {
    for preset in DEVICE_CATALOG.iter() {
      assert!(
        preset
          .brand
          .chars()
          .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-'),
        "{}: brand `{}` is not lowercase kebab",
        preset.id,
        preset.brand
      );
      assert!(!preset.brand.is_empty(), "{}: brand is empty", preset.id);
    }
  }

  #[test]
  fn all_ids_are_lowercase_kebab() {
    for preset in DEVICE_CATALOG.iter() {
      assert!(
        preset
          .id
          .chars()
          .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-'),
        "id `{}` is not lowercase kebab",
        preset.id
      );
    }
  }

  #[test]
  fn ids_include_year_suffix() {
    for preset in DEVICE_CATALOG.iter() {
      let suffix = format!("-{}", preset.year);
      assert!(
        preset.id.ends_with(&suffix),
        "{}: id should end with {}",
        preset.id,
        suffix
      );
    }
  }

  #[test]
  fn find_preset_round_trips() {
    let first = DEVICE_CATALOG.first().expect("catalog is empty");
    let found = find_preset(&first.id);
    assert!(found.is_some());
    assert_eq!(found.unwrap().id, first.id);
  }

  #[test]
  fn find_preset_returns_none_for_unknown() {
    assert!(find_preset("definitely-not-a-real-device-0000").is_none());
  }

  #[test]
  fn verified_overrides_match_real_specs() {
    let s25 = find_preset("samsung-galaxy-s25-ultra-2025").expect("s25 ultra missing");
    assert!(s25.verified_dims);
    assert_eq!(s25.width, 1440);
    assert_eq!(s25.height, 3120);
    assert_eq!(s25.density, 505);

    let pixel_9_pro = find_preset("google-pixel-9-pro-2024").expect("pixel 9 pro missing");
    assert_eq!(pixel_9_pro.width, 1280);
    assert_eq!(pixel_9_pro.height, 2856);
  }

  #[test]
  fn slugify_handles_punctuation_and_case() {
    assert_eq!(
      slugify("Samsung Galaxy S25 Ultra"),
      "samsung-galaxy-s25-ultra"
    );
    assert_eq!(slugify("Fxtec Pro1 X"), "fxtec-pro1-x");
    assert_eq!(slugify("HTC U12 Plus"), "htc-u12-plus");
    assert_eq!(slugify("  Trim Me  "), "trim-me");
    assert_eq!(slugify("Multi---dash"), "multi-dash");
    assert_eq!(slugify("Samsung Galaxy S26+"), "samsung-galaxy-s26-plus");
    assert_eq!(slugify("Razr+"), "razr-plus");
  }

  #[test]
  fn form_factors_match_naming_conventions() {
    for preset in DEVICE_CATALOG.iter() {
      let name = preset.display_name.to_lowercase();
      if name.contains("fold") || name.contains("flip") || name.contains("surface duo") {
        assert_eq!(
          preset.form_factor,
          FormFactor::Foldable,
          "{} should be Foldable",
          preset.id
        );
      } else if (name.contains(" tab ")
        || name.contains(" pad ")
        || name.contains("matepad")
        || name.contains("tab s")
        || name.contains("pad pro")
        || name.contains("fire hd")
        || name.contains("fire max")
        || name.contains("fire 7"))
        && !name.contains("phone")
      {
        assert_eq!(
          preset.form_factor,
          FormFactor::Tablet,
          "{} should be Tablet",
          preset.id
        );
      }
    }
  }
}
