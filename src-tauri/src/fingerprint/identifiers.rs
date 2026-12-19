use super::emulator_tells::scan;
use super::rng::Rng;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Identifiers {
  pub android_id: String,
  pub serial: String,
  pub imei: String,
  pub imsi: String,
  pub iccid: String,
  pub phone_number: String,
  pub wifi_mac: String,
  pub bluetooth_mac: String,
  pub gsf_id: String,
  pub gaid: String,
  pub media_drm_id: String,
  pub carrier: String,
  pub mcc: String,
  pub mnc: String,
  pub country_iso: String,
  pub locale: String,
  pub timezone: String,
}

#[derive(Clone, Copy)]
struct Region {
  carrier: &'static str,
  mcc: &'static str,
  mnc: &'static str,
  country_iso: &'static str,
  locale: &'static str,
  timezone: &'static str,
  calling_code: &'static str,
  subscriber_digits: usize,
  iccid_prefix: &'static str,
}

const REGIONS: &[Region] = &[
  Region {
    carrier: "T-Mobile",
    mcc: "310",
    mnc: "260",
    country_iso: "us",
    locale: "en-US",
    timezone: "America/New_York",
    calling_code: "1",
    subscriber_digits: 10,
    iccid_prefix: "8901260",
  },
  Region {
    carrier: "AT&T",
    mcc: "310",
    mnc: "410",
    country_iso: "us",
    locale: "en-US",
    timezone: "America/Chicago",
    calling_code: "1",
    subscriber_digits: 10,
    iccid_prefix: "8901410",
  },
  Region {
    carrier: "EE",
    mcc: "234",
    mnc: "30",
    country_iso: "gb",
    locale: "en-GB",
    timezone: "Europe/London",
    calling_code: "44",
    subscriber_digits: 10,
    iccid_prefix: "894430",
  },
  Region {
    carrier: "Telekom",
    mcc: "262",
    mnc: "01",
    country_iso: "de",
    locale: "de-DE",
    timezone: "Europe/Berlin",
    calling_code: "49",
    subscriber_digits: 10,
    iccid_prefix: "894902",
  },
  Region {
    carrier: "NTT DOCOMO",
    mcc: "440",
    mnc: "10",
    country_iso: "jp",
    locale: "ja-JP",
    timezone: "Asia/Tokyo",
    calling_code: "81",
    subscriber_digits: 10,
    iccid_prefix: "898110",
  },
  Region {
    carrier: "Telstra",
    mcc: "505",
    mnc: "01",
    country_iso: "au",
    locale: "en-AU",
    timezone: "Australia/Sydney",
    calling_code: "61",
    subscriber_digits: 9,
    iccid_prefix: "896101",
  },
  Region {
    carrier: "Claro",
    mcc: "724",
    mnc: "05",
    country_iso: "br",
    locale: "pt-BR",
    timezone: "America/Sao_Paulo",
    calling_code: "55",
    subscriber_digits: 11,
    iccid_prefix: "895505",
  },
];

const GOOGLE_OUIS: &[[u8; 3]] = &[[0x3c, 0x5a, 0xb4], [0xf8, 0x0f, 0xf9], [0x00, 0x1a, 0x11]];
const SAMSUNG_OUIS: &[[u8; 3]] = &[[0x28, 0x6c, 0x07], [0x5c, 0x0a, 0x5b], [0xac, 0x5f, 0x3e]];
const ONEPLUS_OUIS: &[[u8; 3]] = &[[0x64, 0xa2, 0xf9], [0x94, 0x65, 0x2d]];
const XIAOMI_OUIS: &[[u8; 3]] = &[[0x64, 0xcc, 0x2e], [0x28, 0xe3, 0x1f]];
const MOTOROLA_OUIS: &[[u8; 3]] = &[[0x00, 0x0a, 0x28], [0x40, 0x88, 0x05]];
const SONY_OUIS: &[[u8; 3]] = &[[0x00, 0x1a, 0x80], [0x30, 0x17, 0xc8]];
const GENERIC_OUIS: &[[u8; 3]] = &[
  [0x3c, 0x5a, 0xb4],
  [0x28, 0x6c, 0x07],
  [0x64, 0xa2, 0xf9],
  [0x64, 0xcc, 0x2e],
];
const TACS: &[&str] = &["35161511", "35404911", "35316609", "35292011", "35875408"];

fn luhn_check_digit(digits: &str) -> u8 {
  let mut sum = 0u32;
  for (i, c) in digits.chars().rev().enumerate() {
    let mut digit = c.to_digit(10).unwrap_or(0);
    if i % 2 == 0 {
      digit *= 2;
      if digit > 9 {
        digit -= 9;
      }
    }
    sum += digit;
  }
  ((10 - (sum % 10)) % 10) as u8
}

fn gen_imei(rng: &mut Rng) -> String {
  let body = format!("{}{}", rng.choice(TACS), rng.digits(6, false));
  format!("{body}{}", luhn_check_digit(&body))
}

fn gen_iccid(rng: &mut Rng, prefix: &str) -> String {
  let body = format!("{prefix}{}", rng.digits(18 - prefix.len(), false));
  format!("{body}{}", luhn_check_digit(&body))
}

fn ouis_for_brand(brand: &str) -> &'static [[u8; 3]] {
  match brand {
    "google" => GOOGLE_OUIS,
    "samsung" => SAMSUNG_OUIS,
    "oneplus" => ONEPLUS_OUIS,
    "xiaomi" | "poco" | "redmi" => XIAOMI_OUIS,
    "motorola" => MOTOROLA_OUIS,
    "sony" => SONY_OUIS,
    _ => GENERIC_OUIS,
  }
}

fn gen_mac(rng: &mut Rng, brand: &str) -> String {
  let oui = rng.choice(ouis_for_brand(brand));
  format!(
    "{:02x}:{:02x}:{:02x}:{:02x}:{:02x}:{:02x}",
    oui[0],
    oui[1],
    oui[2],
    rng.below(256),
    rng.below(256),
    rng.below(256),
  )
}

fn gen_serial(rng: &mut Rng) -> String {
  const ALNUM: &[u8] = b"0123456789ABCDEFGHJKLMNPQRSTUVWXYZ";
  for _ in 0..16 {
    let serial: String = (0..10)
      .map(|_| ALNUM[rng.below(ALNUM.len() as u64) as usize] as char)
      .collect();
    if scan(&serial).is_none() {
      return serial;
    }
  }
  rng.digits(10, true)
}

fn gen_gaid(rng: &mut Rng) -> String {
  let mut value = rng.hex(32).into_bytes();
  value[12] = b'4';
  value[16] = b"89ab"[rng.below(4) as usize];
  let value: String = value.into_iter().map(char::from).collect();
  format!(
    "{}-{}-{}-{}-{}",
    &value[0..8],
    &value[8..12],
    &value[12..16],
    &value[16..20],
    &value[20..32]
  )
}

#[cfg(test)]
fn generate(seed: &str) -> Identifiers {
  generate_for_brand(seed, "")
}

pub fn generate_for_brand(seed: &str, brand: &str) -> Identifiers {
  let mut rng = Rng::from_seed(seed);
  let region = *rng.choice(REGIONS);
  let imsi_length = 15usize.saturating_sub(region.mcc.len() + region.mnc.len());
  Identifiers {
    android_id: rng.hex(16),
    serial: gen_serial(&mut rng),
    imei: gen_imei(&mut rng),
    imsi: format!(
      "{}{}{}",
      region.mcc,
      region.mnc,
      rng.digits(imsi_length, false)
    ),
    iccid: gen_iccid(&mut rng, region.iccid_prefix),
    phone_number: format!(
      "+{}{}",
      region.calling_code,
      rng.digits(region.subscriber_digits, true)
    ),
    wifi_mac: gen_mac(&mut rng, brand),
    bluetooth_mac: gen_mac(&mut rng, brand),
    gsf_id: rng.hex(16),
    gaid: gen_gaid(&mut rng),
    media_drm_id: rng.hex(32),
    carrier: region.carrier.to_string(),
    mcc: region.mcc.to_string(),
    mnc: region.mnc.to_string(),
    country_iso: region.country_iso.to_string(),
    locale: region.locale.to_string(),
    timezone: region.timezone.to_string(),
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use std::collections::HashSet;

  fn is_luhn_valid(number: &str) -> bool {
    let sum = number
      .chars()
      .rev()
      .enumerate()
      .map(|(i, c)| {
        let mut digit = c.to_digit(10).unwrap();
        if i % 2 == 1 {
          digit *= 2;
          if digit > 9 {
            digit -= 9;
          }
        }
        digit
      })
      .sum::<u32>();
    sum.is_multiple_of(10)
  }

  #[test]
  fn identifiers_are_stable_and_seeded() {
    assert_eq!(generate("dev-1"), generate("dev-1"));
    assert_ne!(generate("dev-1"), generate("dev-2"));
  }

  #[test]
  fn generated_sets_are_unique() {
    let ids: HashSet<_> = (0..512)
      .map(|i| generate(&format!("identity-{i}")).android_id)
      .collect();
    assert_eq!(ids.len(), 512);
  }

  #[test]
  fn imei_and_iccid_are_luhn_valid() {
    for i in 0..256 {
      let ids = generate(&format!("luhn-{i}"));
      assert_eq!(ids.imei.len(), 15);
      assert!(ids.imei.chars().all(|c| c.is_ascii_digit()));
      assert!(is_luhn_valid(&ids.imei), "{}", ids.imei);
      assert_eq!(ids.iccid.len(), 19);
      assert!(ids.iccid.starts_with("89"));
      assert!(is_luhn_valid(&ids.iccid), "{}", ids.iccid);
    }
  }

  #[test]
  fn region_fields_are_coherent() {
    for i in 0..256 {
      let ids = generate(&format!("region-{i}"));
      assert!(ids.imsi.starts_with(&format!("{}{}", ids.mcc, ids.mnc)));
      assert_eq!(ids.imsi.len(), 15);
      assert!(ids.locale.ends_with(&ids.country_iso.to_ascii_uppercase()));
      assert!(ids.timezone.contains('/'));
      assert!(ids.phone_number.starts_with('+'));
      assert!(ids.phone_number.len() <= 16);
      assert!(!ids.carrier.is_empty());
    }
  }

  #[test]
  fn gaid_has_uuid_v4_version_and_variant() {
    for i in 0..128 {
      let ids = generate(&format!("gaid-{i}"));
      let compact = ids.gaid.replace('-', "");
      assert_eq!(ids.gaid.len(), 36);
      assert_eq!(&compact[12..13], "4");
      assert!(matches!(&compact[16..17], "8" | "9" | "a" | "b"));
    }
  }

  #[test]
  fn android_and_drm_ids_have_exact_hex_formats() {
    for i in 0..128 {
      let ids = generate(&format!("hex-{i}"));
      for (value, len) in [
        (&ids.android_id, 16),
        (&ids.gsf_id, 16),
        (&ids.media_drm_id, 32),
      ] {
        assert_eq!(value.len(), len);
        assert!(
          value
            .chars()
            .all(|c| c.is_ascii_hexdigit() && !c.is_uppercase())
        );
        assert!(value.chars().any(|c| c != '0'));
      }
    }
  }

  #[test]
  fn mac_addresses_match_selected_oem() {
    for brand in ["google", "samsung", "oneplus", "xiaomi", "motorola", "sony"] {
      let ids = generate_for_brand(&format!("mac-{brand}"), brand);
      let expected = ouis_for_brand(brand);
      for mac in [&ids.wifi_mac, &ids.bluetooth_mac] {
        let bytes: Vec<u8> = mac
          .split(':')
          .map(|part| u8::from_str_radix(part, 16).unwrap())
          .collect();
        assert_eq!(bytes.len(), 6);
        assert!(expected.iter().any(|oui| bytes[..3] == oui[..]));
        assert_eq!(bytes[0] & 0b11, 0);
      }
      assert_ne!(ids.wifi_mac, ids.bluetooth_mac);
    }
  }

  #[test]
  fn identifiers_are_tell_free() {
    for i in 0..128 {
      let ids = generate(&format!("clean-{i}"));
      for value in [
        &ids.android_id,
        &ids.serial,
        &ids.imei,
        &ids.imsi,
        &ids.iccid,
        &ids.phone_number,
        &ids.wifi_mac,
        &ids.bluetooth_mac,
        &ids.gsf_id,
        &ids.gaid,
        &ids.media_drm_id,
        &ids.carrier,
        &ids.locale,
        &ids.timezone,
      ] {
        assert!(scan(value).is_none(), "{value}");
      }
    }
  }
}
