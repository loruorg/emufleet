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

/// The parts of a fingerprint, with the value that each one is.
fn parts(fingerprint: &str) -> Option<[(&'static str, &str); 7]> {
  let (who, build) = fingerprint.split_once(&format!(":{RELEASE}/"))?;
  let (build, kind) = build.split_once(':')?;
  let (mut who, mut build) = (who.split('/'), build.split('/'));
  let (kind, tags) = kind.split_once('/')?;
  let all = [
    ("identity.brand", who.next()?),
    ("identity.product", who.next()?),
    ("identity.device", who.next()?),
    ("build.id", build.next()?),
    ("build.incremental", build.next()?),
    ("build.type", kind),
    ("build.tags", tags),
  ];
  let is_whole = who.next().is_none() && build.next().is_none();
  let is_full = all
    .iter()
    .all(|(_, part)| !part.is_empty() && !part.contains(' '));
  (is_whole && is_full).then_some(all)
}

fn build(all: &mut Derive<'_>) {
  // A person who gives a fingerprint means the build that it names.
  let given = all.text("build.fingerprint").to_string();
  if all.is_changed("build.fingerprint") {
    for (path, part) in parts(&given).into_iter().flatten() {
      all.put(path, json!(part));
    }
  }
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

/// System properties that other values make.
const MADE_PROPERTIES: &[&str] = &[
  "ro.product.brand",
  "ro.product.manufacturer",
  "ro.product.model",
  "ro.product.device",
  "ro.product.name",
  "ro.product.board",
  "ro.product.first_api_level",
  "ro.product.cpu.abi",
  "ro.product.cpu.abilist",
  "ro.product.cpu.abilist32",
  "ro.product.cpu.abilist64",
  "ro.build.product",
  "ro.build.flavor",
  "ro.build.id",
  "ro.build.display.id",
  "ro.build.version.incremental",
  "ro.build.version.security_patch",
  "ro.build.version.base_os",
  "ro.build.date",
  "ro.build.date.utc",
  "ro.build.type",
  "ro.build.tags",
  "ro.build.user",
  "ro.build.host",
  "ro.build.fingerprint",
  "ro.build.description",
  "ro.hardware",
  "ro.boot.hardware",
  "ro.board.platform",
  "ro.soc.manufacturer",
  "ro.soc.model",
  "ro.bootloader",
  "ro.boot.bootloader",
  "ro.serialno",
  "ro.boot.serialno",
  "ro.config.low_ram",
  "ro.sf.lcd_density",
  "gsm.version.baseband",
  "net.bt.name",
  "dalvik.vm.heapgrowthlimit",
  "dalvik.vm.heapsize",
  "persist.sys.locale",
  "persist.sys.timezone",
  "persist.radio.multisim.config",
  "ro.opengles.version",
  "gsm.sim.state",
  "gsm.sim.operator.numeric",
  "gsm.sim.operator.alpha",
  "gsm.sim.operator.iso-country",
  "gsm.operator.alpha",
  "gsm.operator.iso-country",
  "gsm.operator.numeric",
  "gsm.operator.isroaming",
  "gsm.network.type",
  "gsm.current.phone-type",
  // Each phone has the same Android.
  "ro.build.version.release",
  "ro.build.version.release_or_codename",
  "ro.build.version.release_or_preview_display",
  "ro.build.version.sdk",
  "ro.build.version.preview_sdk",
  "ro.build.version.preview_sdk_fingerprint",
  "ro.build.version.codename",
  "ro.build.version.all_codenames",
  "ro.build.version.known_codenames",
  "ro.build.version.min_supported_target_sdk",
];

/// What a phone says after a check of its start. No such check takes place here, so no phone says it. How a model is
/// built, such as `ro.adb.secure`, is another thing.
fn is_of_verified_start(name: &str) -> bool {
  const STARTS: [&str; 5] = [
    "partition.",
    "ro.boot.vbmeta.",
    "ro.boot.verity",
    "ro.secureboot.",
    "vendor.boot.",
  ];
  const NAMES: [&str; 6] = [
    "ro.boot.avb_version",
    "ro.boot.flash.locked",
    "ro.boot.secureboot",
    "ro.boot.verifiedbootstate",
    "ro.boot.warranty_bit",
    "ro.warranty_bit",
  ];
  NAMES.contains(&name) || STARTS.iter().any(|start| name.starts_with(start))
}

/// Android's own settings that other values make, by table.
const MADE_SETTINGS: &[(&str, &str)] = &[
  ("global", "device_name"),
  ("global", "low_power"),
  ("global", "airplane_mode_on"),
  ("global", "bluetooth_on"),
  ("secure", "bluetooth_name"),
  ("secure", "bluetooth_address"),
  ("secure", "android_id"),
  ("secure", "location_mode"),
  ("system", "screen_brightness"),
  ("system", "screen_off_timeout"),
  ("system", "font_scale"),
  ("system", "time_12_24"),
];

/// The fingerprint says again what other values say, so it has to agree.
fn check_fingerprint(device: &Object) -> Result<(), Fault> {
  const PATH: &str = "build.fingerprint";
  let text = |path: &str| {
    get(device, path)
      .and_then(Value::as_str)
      .unwrap_or_default()
  };
  let Some(parts) = parts(text(PATH)) else {
    return Err(Fault::new(
      PATH,
      format!("must have the form brand/product/device:{RELEASE}/id/incremental:type/tags."),
    ));
  };
  match parts.iter().find(|(path, part)| text(path) != *part) {
    Some((path, part)) => Err(Fault::new(
      PATH,
      format!("says {part:?}, and {path} is {:?}.", text(path)),
    )),
    None => Ok(()),
  }
}

/// One fact has one place. A property or a setting that another value makes
/// would be a second one.
fn check_names(device: &Object) -> Result<(), Fault> {
  let taken = |path: &str, name: &str| {
    let says = format!("has {name}, which another value of the phone makes. Change that one.");
    Err(Fault::new(path, says))
  };
  let properties = get(device, "build.properties").and_then(Value::as_object);
  for (partition, own) in properties.into_iter().flatten() {
    let names = || own.as_object().into_iter().flat_map(Object::keys);
    if let Some(name) = names().find(|name| is_of_verified_start(name)) {
      let says = format!("has {name}. No phone here says that its start was verified. Remove it.");
      return Err(Fault::new(&format!("build.properties.{partition}"), says));
    }
    if let Some(name) = names().find(|name| MADE_PROPERTIES.contains(&name.as_str())) {
      return taken(&format!("build.properties.{partition}"), name);
    }
  }
  for (table, name) in MADE_SETTINGS {
    let path = format!("settings.{table}");
    let own = get(device, &path).and_then(Value::as_object);
    if own.is_some_and(|own| own.contains_key(*name)) {
      return taken(&path, name);
    }
  }
  Ok(())
}

/// Check what the schema cannot say: values that do not fit each other, and
/// check digits.
pub fn check_fit(device: &Object) -> Result<(), Fault> {
  let text = |path: &str| {
    get(device, path)
      .and_then(Value::as_str)
      .unwrap_or_default()
  };
  let number = |path: &str| {
    get(device, path)
      .and_then(Value::as_u64)
      .unwrap_or_default()
  };
  check_fingerprint(device)?;
  check_names(device)?;
  let imeis = get(device, "sim.imei").and_then(Value::as_array);
  let (imeis, slots) = (imeis.map_or(&[][..], Vec::as_slice), number("sim.slots"));
  if imeis.len() as u64 > slots {
    return Err(Fault::new(
      "sim.imei",
      format!("has more entries than the phone has slots, which is {slots}."),
    ));
  }
  for (index, imei) in imeis.iter().enumerate() {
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
  for (part, whole) in [
    ("memory.heap_growth_limit_mb", "memory.heap_size_mb"),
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
