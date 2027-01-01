//! Makes what is a phone's own: identifiers, the SIM card, the networks around
//! it, and the state of a phone in use.
//!
//! Everything comes from the seed of the phone. Nothing is taken from a real
//! phone or person: numbers are random and only their form is real, with the
//! type codes and prefixes of the maker, the codes of the operator and right
//! check digits.

use super::catalog::{Model, SerialForm, Variant};
use super::countries::{Country, Operator, Zone};
use super::rng::Rng;
use super::values::{Object, merge};
use serde_json::{Value, json};

const DAY_MS: i64 = 86_400_000;
/// Degrees around the city of a time zone, about 2 km.
const AROUND_CITY: f64 = 0.02;
const UPPER: &str = "0123456789ABCDEFGHJKLMNPQRSTVWXYZ";

/// Where a phone is. `operator` is one of `country`.
#[derive(Debug, Clone, Copy)]
pub struct Home<'a> {
  pub country: &'a Country,
  pub operator: &'a Operator,
  pub zone: &'a Zone,
}

fn object(value: Value) -> Object {
  match value {
    Value::Object(object) => object,
    _ => Object::new(),
  }
}

/// Everything of a phone that its model does not give.
pub fn make(model: &Model, variant: Variant, home: Home<'_>, seed: &str, now: i64) -> Object {
  let mut made = own(model, variant, seed, now);
  merge(&mut made, &regional(model, home, seed));
  made
}

/// What stays when the phone goes to another country.
fn own(model: &Model, variant: Variant, seed: &str, now: i64) -> Object {
  let mut rng = Rng::new(seed, "state");
  let total = model.ram_bytes(variant);
  let storage = Model::storage_bytes(variant);
  let part = |bytes: u64, share: f64| (bytes as f64 * share / 4096.0) as u64 * 4096;
  let up_for = rng.between(DAY_MS / 2, 9 * DAY_MS);
  let mut own = object(json!({
    "identity": {
      "serial": serial(model.serial, seed),
      "android_id": Rng::new(seed, "android id").hex(16),
    },
    "memory": {
      "available_bytes": part(total, 0.28 + 0.2 * rng.share()),
      "storage_free_bytes": part(storage, 0.3 + 0.45 * rng.share()),
    },
    "screen": { "brightness": rng.between(70, 170) },
    "battery": {
      "percent": rng.between(38, 94),
      "plugged": "none",
      "health": "good",
      "temperature": rng.between(240, 310) as f64 / 10.0,
      "current_ma": -rng.between(180, 420),
      "cycles": rng.between(12, 260),
      "is_power_save": false,
    },
    "audio": {
      "is_headset_plugged": false,
      "volumes": {
        "music": rng.between(4, 12),
        "ring": rng.between(3, 7),
        "alarm": rng.between(3, 7),
        "notification": rng.between(3, 7),
        "voice_call": rng.between(2, 5),
        "system": rng.between(3, 7),
      },
    },
    "bluetooth": {
      "is_on": true,
      "address": address(model, seed, "bluetooth"),
      "paired": [],
    },
    "network": {
      "kind": "wifi",
      "is_vpn": false,
      "is_airplane": false,
      "wifi": { "mac_address": address(model, seed, "wifi") },
    },
    "clock": { "offset_ms": 0, "started_at": now - up_for },
    "apps": [],
    "files": [],
    "settings": { "global": {}, "secure": {}, "system": {} },
    "web": {},
    "contacts": [],
    "messages": [],
    "calls": [],
    "events": [],
  }));
  if model.slots > 0 {
    let mut rng = Rng::new(seed, "imei");
    let kind = rng.choose(&model.imei_types).clone();
    let all: Vec<String> = (0..model.slots).map(|_| imei(&kind, &mut rng)).collect();
    merge(&mut own, &object(json!({ "sim": { "imei": all } })));
  }
  own
}

/// What a phone gets from the country that it is in.
pub fn regional(model: &Model, home: Home<'_>, seed: &str) -> Object {
  let Home {
    country,
    operator,
    zone,
  } = home;
  let mut region = object(json!({
    "region": {
      "locale": country.locales[0],
      "time_zone": zone.name,
      "is_24_hour": country.is_24_hour,
      "font_scale": 1.0,
    },
    "place": place(zone.latitude, zone.longitude, Some(zone.altitude), seed),
    "network": { "wifi": wifi(model, seed) },
  }));
  let sim = if model.slots == 0 {
    json!({ "sim": { "state": "absent", "slots": 0, "imei": [] } })
  } else {
    json!({
      "sim": sim(country, operator, model.slots, seed),
      "network": { "mobile": mobile(operator, seed) },
    })
  };
  merge(&mut region, &object(sim));
  region
}

/// A degree with 6 digits after the point, which is about 10 cm.
pub fn round_degrees(degrees: f64) -> f64 {
  (degrees * 1e6).round() / 1e6
}

/// How exactly a phone knows where it is.
#[derive(Debug)]
pub struct Near(Rng);

impl Near {
  pub fn new(seed: &str) -> Self {
    Self(Rng::new(seed, "near"))
  }

  /// Meters. It changes a little from fix to fix.
  pub fn accuracy(&mut self) -> f64 {
    (30.0 + 40.0 * self.0.share()).round() / 10.0
  }
}

/// A place near a point, as a phone at rest finds it.
pub fn place(latitude: f64, longitude: f64, altitude: Option<f64>, seed: &str) -> Value {
  let mut rng = Rng::new(seed, "place");
  let mut near = |degrees: f64| {
    round_degrees(degrees + (rng.share() - 0.5) * 2.0 * AROUND_CITY)
  };
  let (latitude, longitude) = (near(latitude), near(longitude));
  let tenth = |number: f64| (number * 10.0).round() / 10.0;
  json!({
    "latitude": latitude,
    "longitude": longitude,
    "altitude": tenth(altitude.unwrap_or(40.0) + 2.0 + 12.0 * rng.share()),
    "accuracy": tenth(4.0 + 12.0 * rng.share()),
    "vertical_accuracy": tenth(1.5 + 4.0 * rng.share()),
    "speed": 0.0,
    "bearing": 0.0,
    "providers": ["gps", "network", "fused"],
    "is_on": true,
    "satellites": rng.between(14, 32),
  })
}

fn sim(country: &Country, operator: &Operator, slots: u32, seed: &str) -> Value {
  let mut rng = Rng::new(seed, &format!("sim {}", operator.code));
  let number = match country.numbers.as_slice() {
    [] => String::new(),
    ranges => {
      let range = rng.choose(ranges).clone();
      rng.fill(&range)
    }
  };
  json!({
    "state": "ready",
    "operator": operator.code,
    "operator_name": operator.name,
    "country": country.code.to_lowercase(),
    "imsi": format!("{}{}", operator.code, rng.digits(15 - operator.code.len())),
    "iccid": iccid(&country.calling, &operator.code, &mut rng),
    "number": number,
    "slots": slots,
  })
}

/// 19 digits: 89 for telephones, the country, the operator, the card and a
/// check digit.
fn iccid(calling: &str, operator: &str, rng: &mut Rng) -> String {
  let start = format!("89{calling:0>2}{}", Operator::parts(operator).1);
  let body = format!("{start}{}", rng.digits(18 - start.len()));
  format!("{body}{}", check_digit(&body))
}

/// The address that the phone has in a mobile network.
pub fn mobile_address(seed: &str) -> (String, String) {
  let mut rng = Rng::new(seed, "mobile address");
  let (a, b) = (rng.between(1, 255), rng.between(0, 255));
  let last = rng.between(0, 62) * 4 + 1;
  (
    format!("10.{a}.{b}.{last}/30"),
    format!("10.{a}.{b}.{}", last + 1),
  )
}

/// The address that the phone has at home.
pub fn wifi_address(seed: &str) -> (String, String) {
  let mut rng = Rng::new(seed, "home address");
  let net = *rng.choose(&[0, 1, 1, 1, 2, 178]);
  let own = rng.between(20, 200);
  (
    format!("192.168.{net}.{own}/24"),
    format!("192.168.{net}.1"),
  )
}

fn wifi(model: &Model, seed: &str) -> Value {
  let mut rng = Rng::new(seed, "home");
  let standard = model.wifi.as_str();
  let speed = match standard {
    "be" => rng.between(1900, 2882),
    "ax" => rng.between(860, 1201),
    "ac" => rng.between(390, 866),
    _ => rng.between(65, 144),
  };
  let channels: &[u32] = if standard == "n" {
    &[2412, 2437, 2462]
  } else {
    &[5180, 5200, 5220, 5240, 5260, 5500]
  };
  let nearby: Vec<Value> = (0..rng.between(2, 7))
    .map(|_| {
      json!({
        "ssid": network_name(&mut rng),
        "bssid": access_point(&mut rng),
        "frequency_mhz": *rng.choose(&[2412, 2437, 2462, 5180, 5240, 5500]),
        "rssi_dbm": -rng.between(66, 91),
      })
    })
    .collect();
  json!({
    "ssid": network_name(&mut rng),
    "bssid": access_point(&mut rng),
    "frequency_mhz": *rng.choose(channels),
    "rssi_dbm": -rng.between(41, 64),
    "link_mbps": speed,
    "standard": standard,
    "security": "wpa2",
    "nearby": nearby,
  })
}

fn network_name(rng: &mut Rng) -> String {
  let form = *rng.choose(&[
    "TP-Link_@@@@",
    "NETGEAR##",
    "ASUS_@@",
    "Home-@@@@",
    "WLAN-######",
    "WiFi-####",
    "Linksys#####",
  ]);
  let filled = rng.fill(form);
  let letter = |c| match c {
    '@' => rng.text("0123456789ABCDEF", 1),
    c => String::from(c),
  };
  filled.chars().map(letter).collect()
}

/// An address that says by itself that no maker gave it, as many access points
/// have for their second network. So it is never the one of a real place.
fn access_point(rng: &mut Rng) -> String {
  let first = rng.between(0, 64) * 4 + 2;
  let rest: Vec<String> = (0..5)
    .map(|_| format!("{:02x}", rng.between(0, 256)))
    .collect();
  format!("{first:02x}:{}", rest.join(":"))
}

fn mobile(operator: &Operator, seed: &str) -> Value {
  let mut rng = Rng::new(seed, &format!("cell {}", operator.code));
  let (mcc, mnc) = Operator::parts(&operator.code);
  json!({
    "type": "lte",
    "signal_dbm": -rng.between(84, 108),
    "is_roaming": false,
    "cell": {
      "mcc": mcc,
      "mnc": mnc,
      "area": rng.between(1_000, 65_000),
      "id": rng.between(20_000, 1_000_000) * 256 + rng.between(1, 24),
      "physical_id": rng.between(0, 504),
      "channel": channel("lte", mcc, seed),
    },
  })
}

/// A radio channel that operators of this part of the world use.
pub fn channel(technology: &str, mcc: &str, seed: &str) -> i64 {
  let mut rng = Rng::new(seed, technology);
  let is_america = mcc.starts_with('3') || mcc.starts_with('7');
  let (low, high) = match (technology, is_america) {
    ("5g", true) => (501_390, 530_000),
    ("5g", false) => (630_000, 650_000),
    ("lte", true) => *rng.choose(&[(600, 1_200), (66_436, 67_336), (5_010, 5_180)]),
    ("lte", false) => *rng.choose(&[(1_200, 1_950), (2_750, 3_450), (6_150, 6_450)]),
    ("3g", true) => (9_662, 9_938),
    ("3g", false) => (10_562, 10_838),
    (_, true) => (512, 810),
    (_, false) => (1, 124),
  };
  rng.between(low, high)
}

fn imei(kind: &str, rng: &mut Rng) -> String {
  let body = format!("{kind}{}", rng.digits(6));
  format!("{body}{}", check_digit(&body))
}

/// The digit that makes the Luhn sum of a number right.
pub fn check_digit(body: &str) -> u32 {
  let digits = body.chars().rev().filter_map(|c| c.to_digit(10));
  let sum: u32 = digits
    .enumerate()
    .map(|(index, digit)| match index % 2 {
      0 if digit > 4 => digit * 2 - 9,
      0 => digit * 2,
      _ => digit,
    })
    .sum();
  (10 - sum % 10) % 10
}

/// True when the last digit is the check digit of the others.
pub fn has_check_digit(number: &str) -> bool {
  number.split_at_checked(number.len().saturating_sub(1)).is_some_and(|(body, last)| {
    last.parse() == Ok(check_digit(body))
  })
}

fn address(model: &Model, seed: &str, purpose: &str) -> String {
  let mut rng = Rng::new(seed, purpose);
  let prefix = rng.choose(model.prefixes()).clone();
  let rest: Vec<String> = (0..3)
    .map(|_| format!("{:02x}", rng.between(0, 256)))
    .collect();
  format!("{prefix}:{}", rest.join(":"))
}

fn serial(form: SerialForm, seed: &str) -> String {
  let mut rng = Rng::new(seed, "serial");
  match form {
    SerialForm::Google => format!(
      "{}{}{:02}1FD{}{}00{}",
      rng.between(2, 5),
      rng.between(1, 8),
      rng.between(1, 53),
      rng.choose(&["H", "J", "F"]),
      rng.choose(&["2", "6", "H", "G"]),
      rng.text(UPPER, 3),
    ),
    SerialForm::Samsung => format!("R5C{}", {
      let year = rng.choose(&["T", "W", "X"]).to_string();
      let month = rng.text("123456789ABC", 1);
      format!("{year}{month}{}{}", rng.digits(1), rng.text(UPPER, 5))
    }),
    SerialForm::Hex => rng.hex(8),
    SerialForm::Letters16 => rng.text(UPPER, 16),
    SerialForm::Motorola => format!("ZY22{}", rng.text(UPPER, 6)),
    SerialForm::Sony => format!("HQ6{}{}", rng.digits(1), rng.text(UPPER, 6)),
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn check_digits_are_those_of_known_examples() {
    // The examples of the standards for cards and for IMEIs.
    assert_eq!(check_digit("7992739871"), 3);
    assert_eq!(check_digit("49015420323751"), 8);
    assert!(has_check_digit("490154203237518"));
    assert!(!has_check_digit("490154203237519") && !has_check_digit(""));
  }

  #[test]
  fn an_access_point_never_has_the_address_of_a_maker() {
    let mut rng = Rng::new("a", "b");
    for _ in 0..200 {
      let address = access_point(&mut rng);
      let first = u8::from_str_radix(&address[..2], 16).expect("hex");
      assert_eq!((first & 2, first & 1), (2, 0), "{address}");
      assert_eq!(address.len(), 17);
    }
  }

  #[test]
  fn numbers_of_phones_come_only_from_free_ranges() {
    let (of_us, us) = Country::with_operator("310260").expect("operator");
    let number = sim(of_us, us, 1, "a")["number"].clone();
    assert!(number.as_str().is_some_and(|number| {
      number.len() == 12 && number.starts_with("+1") && &number[5..10] == "55501"
    }));
    let (of_pl, pl) = Country::with_operator("26006").expect("operator");
    assert_eq!(sim(of_pl, pl, 1, "a")["number"], "");
  }
}
