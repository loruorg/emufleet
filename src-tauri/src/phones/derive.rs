//! Values that follow from others, and values that must fit each other.
//!
//! A value that somebody changed stays. Each other one follows: a new build
//! number is in the fingerprint as well, and an operator brings its name and
//! its country.

use super::countries::{Country, Operator};
use super::made;
use super::values::{Fault, Object, get, has, set};
use serde_json::{Value, json};

/// What says the Android version in a fingerprint.
const RELEASE: &str = "14";
/// Volts of a lithium cell when it is empty and when it is full.
const EMPTY_MV: f64 = 3_450.0;
const FULL_MV: f64 = 4_420.0;

struct Derive<'a> {
  device: &'a mut Object,
  changes: &'a Object,
}

impl Derive<'_> {
  fn text(&self, path: &str) -> &str {
    get(self.device, path)
      .and_then(Value::as_str)
      .unwrap_or_default()
  }

  fn is_changed(&self, path: &str) -> bool {
    has(self.changes, path)
  }

  /// Give a value, unless somebody has changed it.
  fn put(&mut self, path: &str, value: Value) {
    if !self.is_changed(path) {
      set(self.device, path, value);
    }
  }

  fn drop(&mut self, group: &str, names: &[&str]) {
    for name in names {
      if !self.is_changed(&format!("{group}.{name}"))
        && let Some(Value::Object(group)) = self.device.get_mut(group)
      {
        group.remove(*name);
      }
    }
  }
}

/// Complete a phone from its model, its own values and its changes. `seed` is
/// for what has to be made on the way.
pub fn derive(device: &mut Object, changes: &Object, seed: &str) {
  let mut all = Derive { device, changes };
  build(&mut all);
  battery(&mut all);
  sim(&mut all, seed);
  network(&mut all, seed);
}

fn build(all: &mut Derive<'_>) {
  // Some makers show a number of their own there. It stays.
  let shows_id = all.text("build.display") == all.text("build.id");
  if all.is_changed("build.id") && !shows_id {
    let model_id = all.text("build.fingerprint").split('/').nth(3);
    if model_id.is_some_and(|id| id == all.text("build.display")) {
      all.put("build.display", json!(all.text("build.id")));
    }
  }
  let fingerprint = format!(
    "{}/{}/{}:{RELEASE}/{}/{}:{}/{}",
    all.text("identity.brand"),
    all.text("identity.product"),
    all.text("identity.device"),
    all.text("build.id"),
    all.text("build.incremental"),
    all.text("build.type"),
    all.text("build.tags"),
  );
  all.put("build.fingerprint", json!(fingerprint));
}

fn battery(all: &mut Derive<'_>) {
  let number = |path: &str| get(all.device, path).and_then(Value::as_f64);
  let percent = number("battery.percent").unwrap_or(50.0);
  let current = number("battery.current_ma").unwrap_or(-250.0).abs();
  let is_plugged = all.text("battery.plugged") != "none";
  let status = match (is_plugged, percent >= 100.0) {
    (false, _) => "discharging",
    (true, false) => "charging",
    (true, true) => "full",
  };
  all.put("battery.status", json!(status));
  let current = match all.text("battery.status") {
    "charging" => current.max(900.0),
    "discharging" => -current,
    _ => 0.0,
  };
  let voltage = EMPTY_MV + (FULL_MV - EMPTY_MV) * percent / 100.0;
  all.put("battery.current_ma", json!(current as i64));
  all.put("battery.voltage_mv", json!(voltage as i64));
}

fn sim(all: &mut Derive<'_>, seed: &str) {
  if all.text("sim.state") == "absent" {
    let card = [
      "operator",
      "operator_name",
      "country",
      "imsi",
      "iccid",
      "number",
    ];
    all.drop("sim", &card);
    return;
  }
  if !all.is_changed("sim.operator") {
    return;
  }
  let code = all.text("sim.operator").to_string();
  let (mcc, mnc) = Operator::parts(&code);
  if let Some((country, operator)) = Country::with_operator(&code) {
    all.put("sim.operator_name", json!(operator.name));
    all.put("sim.country", json!(country.code.to_lowercase()));
  }
  let mut rng = super::rng::Rng::new(seed, &format!("imsi {code}"));
  let imsi = format!("{code}{}", rng.digits(15_usize.saturating_sub(code.len())));
  all.put("sim.imsi", json!(imsi));
  if has(all.device, "network.mobile") {
    all.put("network.mobile.cell.mcc", json!(mcc));
    all.put("network.mobile.cell.mnc", json!(mnc));
  }
}

fn network(all: &mut Derive<'_>, seed: &str) {
  let is_airplane = get(all.device, "network.is_airplane") == Some(&json!(true));
  if is_airplane && all.text("network.kind") == "mobile" {
    all.put("network.kind", json!("none"));
  }
  let is_mobile = all.text("network.kind") == "mobile";
  let (address, gateway) = if is_mobile {
    made::mobile_address(seed)
  } else {
    made::wifi_address(seed)
  };
  all.put("network.is_metered", json!(is_mobile));
  all.put("network.addresses", json!([address]));
  all.put("network.gateway", json!(gateway));
  all.put("network.dns", json!([all.text("network.gateway")]));
  if all.is_changed("network.mobile.type") {
    let technology = all.text("network.mobile.type");
    let mcc = all.text("network.mobile.cell.mcc");
    let channel = made::channel(technology, mcc, seed);
    all.put("network.mobile.cell.channel", json!(channel));
  }
}

/// Check what the schema cannot say: values that do not fit each other, and
/// check digits.
pub fn check_fit(device: &Object) -> Result<(), Fault> {
  let text = |path: &str| {
    get(device, path)
      .and_then(Value::as_str)
      .unwrap_or_default()
  };
  let imeis = get(device, "sim.imei")
    .and_then(Value::as_array)
    .into_iter()
    .flatten();
  for (index, imei) in imeis.enumerate() {
    if !made::has_check_digit(imei.as_str().unwrap_or_default()) {
      return Err(Fault::new(
        &format!("sim.imei[{index}]"),
        "has a wrong last digit.",
      ));
    }
  }
  if has(device, "sim.iccid")
    && text("sim.iccid").len() == 19
    && !made::has_check_digit(text("sim.iccid"))
  {
    return Err(Fault::new("sim.iccid", "has a wrong last digit."));
  }
  if has(device, "sim.imsi") && !text("sim.imsi").starts_with(text("sim.operator")) {
    return Err(Fault::new(
      "sim.imsi",
      format!("must begin with the operator, {}.", text("sim.operator")),
    ));
  }
  if text("network.kind") == "mobile" && text("sim.state") != "ready" {
    return Err(Fault::new(
      "network.kind",
      "cannot be mobile: the phone has no SIM card that works.",
    ));
  }
  let number = |path: &str| {
    get(device, path)
      .and_then(Value::as_u64)
      .unwrap_or_default()
  };
  for (part, whole) in [
    ("memory.available_bytes", "memory.total_bytes"),
    ("memory.storage_free_bytes", "memory.storage_total_bytes"),
  ] {
    if number(part) > number(whole) {
      return Err(Fault::new(part, format!("is more than {whole}.")));
    }
  }
  let rate = get(device, "screen.refresh_rate").and_then(Value::as_f64);
  let rates = get(device, "screen.refresh_rates")
    .and_then(Value::as_array)
    .into_iter()
    .flatten();
  if !rates
    .filter_map(Value::as_f64)
    .any(|known| Some(known) == rate)
  {
    return Err(Fault::new(
      "screen.refresh_rate",
      "must be one of screen.refresh_rates.",
    ));
  }
  Ok(())
}
