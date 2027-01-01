//! Every model of the catalog against the schema, and what a phone promises.

use super::catalog::{Kind, Model};
use super::derive::check_fit;
use super::made::has_check_digit;
use super::model::{FailureKind, Route};
use super::store::{Exit, FILE_NAME, Phones, Record, Wanted};
use super::values::{self, Object, get};
use serde_json::{Value, json};
use std::collections::HashSet;

fn object(value: Value) -> Object {
  value.as_object().expect("object").clone()
}

fn open() -> (tempfile::TempDir, Phones) {
  let folder = tempfile::tempdir().expect("folder");
  let phones = Phones::open(folder.path());
  (folder, phones)
}

fn make(phones: &Phones, model: &str, country: &str) -> Record {
  let wanted = Wanted {
    model: model.into(),
    country: Some(country.into()),
    ..Wanted::default()
  };
  phones.create(wanted).expect("phone")
}

fn text<'a>(device: &'a Object, path: &str) -> &'a str {
  get(device, path)
    .and_then(Value::as_str)
    .unwrap_or_else(|| panic!("{path}"))
}

fn number(device: &Object, path: &str) -> f64 {
  get(device, path)
    .and_then(Value::as_f64)
    .unwrap_or_else(|| panic!("{path}"))
}

// ---------------------------------------------------------------------------
// The catalog
// ---------------------------------------------------------------------------

#[test]
fn every_model_makes_a_phone_that_the_schema_takes() {
  let (_folder, phones) = open();
  for model in Model::all() {
    for variant in &model.variants {
      let wanted = Wanted {
        model: model.id.clone(),
        variant: Some(*variant),
        country: Some("DE".into()),
        ..Wanted::default()
      };
      let device = phones.create(wanted).expect("phone").device();
      values::check(&device).unwrap_or_else(|fault| panic!("{}: {}", model.id, fault.message));
      check_fit(&device).unwrap_or_else(|fault| panic!("{}: {}", model.id, fault.message));
      // Every value has a default, so a screen never shows a hole.
      for path in EACH_PHONE_HAS {
        assert!(values::has(&device, path), "{}: no {path}", model.id);
      }
    }
  }
}

const EACH_PHONE_HAS: &[&str] = &[
  "identity.brand",
  "identity.manufacturer",
  "identity.model",
  "identity.device",
  "identity.product",
  "identity.board",
  "identity.hardware",
  "identity.platform",
  "identity.soc_manufacturer",
  "identity.soc_model",
  "identity.bootloader",
  "identity.serial",
  "identity.android_id",
  "identity.name",
  "build.id",
  "build.display",
  "build.incremental",
  "build.security_patch",
  "build.time",
  "build.fingerprint",
  "build.first_api_level",
  "build.kernel_release",
  "build.properties.vendor",
  "processor.abis",
  "processor.cores",
  "memory.total_bytes",
  "memory.available_bytes",
  "memory.storage_total_bytes",
  "memory.storage_free_bytes",
  "memory.heap_size_mb",
  "graphics.vendor",
  "graphics.renderer",
  "graphics.version",
  "graphics.extensions",
  "screen.width",
  "screen.height",
  "screen.density",
  "screen.x_dpi",
  "screen.y_dpi",
  "screen.refresh_rate",
  "screen.status_bar_height",
  "screen.navigation_bar_height",
  "screen.corner_radius",
  "screen.brightness",
  "battery.percent",
  "battery.status",
  "battery.voltage_mv",
  "battery.capacity_mah",
  "place.latitude",
  "place.altitude",
  "network.kind",
  "network.addresses",
  "network.gateway",
  "network.dns",
  "network.wifi.ssid",
  "network.wifi.mac_address",
  "sim.state",
  "sensors",
  "cameras",
  "codecs",
  "audio.sample_rate",
  "bluetooth.address",
  "features",
  "region.locale",
  "region.time_zone",
  "clock.started_at",
];

#[test]
fn the_facts_of_each_model_fit_together() {
  let mut ids = HashSet::new();
  for model in Model::all() {
    let id = &model.id;
    assert!(ids.insert(id), "{id} twice");
    assert!(
      id.chars()
        .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
    );
    assert!(!model.sources.is_empty() && model.sources.iter().all(|s| s.starts_with("https://")));
    let device = &model.device;
    let build = &device["build"];

    // The build is one of Android 14, and its parts say the same.
    let fingerprint = build["fingerprint"].as_str().expect("fingerprint");
    let who = |name: &str| device["identity"][name].as_str().expect("identity");
    let wanted = format!(
      "{}/{}/{}:14/{}/{}:user/release-keys",
      who("brand"),
      who("product"),
      who("device"),
      build["id"].as_str().expect("id"),
      build["incremental"].as_str().expect("incremental"),
    );
    assert_eq!(fingerprint, wanted, "{id}");
    let patch = build["security_patch"].as_str().expect("patch");
    assert!(
      ("2023-08-01".."2025-12-31").contains(&patch),
      "{id}: {patch}"
    );
    let kernel = build["kernel_release"].as_str().expect("kernel");
    assert!(kernel.starts_with(['4', '5', '6']), "{id}: {kernel}");

    // The screen has the size that its pixels and its density say.
    let screen = object(device["screen"].clone());
    let side = number(&screen, "width").hypot(number(&screen, "height"));
    let inches = side / number(&screen, "x_dpi");
    assert!((inches - model.diagonal).abs() < 0.05, "{id}: {inches}");
    let front = &model.front;
    assert!(
      front.screen.width < front.width && front.screen.height < front.height,
      "{id}"
    );
    if let Some(camera) = &front.camera {
      let half = camera.height / 2.0;
      assert!(
        camera.y - half >= front.screen.y - 0.1,
        "{id}: the camera is not on the glass"
      );
      assert!(
        camera.y + half < front.screen.y + front.screen.height / 8.0,
        "{id}"
      );
      assert!((0.0..front.width).contains(&camera.x), "{id}");
    }

    let cores = device["processor"]["cores"].as_array().expect("cores");
    assert!((8..=10).contains(&cores.len()), "{id}");
    for core in cores {
      assert!(core["min_khz"].as_u64() < core["max_khz"].as_u64(), "{id}");
    }
    let sensors = device["sensors"].as_array().expect("sensors");
    let has = |kind: &str| sensors.iter().any(|sensor| sensor["type"] == kind);
    assert!(
      has("android.sensor.accelerometer") && has("android.sensor.light"),
      "{id}"
    );
    // An app that looks for a feature finds the sensor, and the other way.
    for (kind, feature) in [
      ("accelerometer", "accelerometer"),
      ("gyroscope", "gyroscope"),
      ("light", "light"),
      ("pressure", "barometer"),
      ("step_counter", "stepcounter"),
      ("step_detector", "stepdetector"),
    ] {
      let feature = format!("android.hardware.sensor.{feature}");
      let has_feature = device["features"].get(&feature).is_some();
      assert_eq!(
        has(&format!("android.sensor.{kind}")),
        has_feature,
        "{id}: {kind}"
      );
    }

    if model.slots == 0 {
      assert_eq!(model.kind, Kind::Tablet, "{id}");
    } else {
      assert!(!model.imei_types.is_empty(), "{id}");
      assert!(model.imei_types.iter().all(|t| t.len() == 8), "{id}");
    }
    assert!(!model.prefixes().is_empty(), "{id}");
    for variant in &model.variants {
      assert!(
        model.ram_bytes(*variant) > variant.ram * 900_000_000,
        "{id}"
      );
    }
  }
  assert!(ids.len() >= 30, "{} models", ids.len());
}

#[test]
fn no_model_names_another_program() {
  for model in Model::all() {
    let text = Value::Object(model.device.clone())
      .to_string()
      .to_lowercase();
    for word in [
      "bareapk",
      "emufleet",
      "goldfish",
      "ranchu",
      "emulator",
      "sdk_gphone",
    ] {
      assert!(!text.contains(word), "{}: {word}", model.id);
    }
  }
}

#[test]
fn no_phone_says_that_its_start_was_verified() {
  for name in [
    "ro.boot.verifiedbootstate",
    "ro.boot.vbmeta.device_state",
    "ro.boot.flash.locked",
    "ro.boot.veritymode",
  ] {
    let mut device = Model::first().device.clone();
    let given = json!({ "build": { "properties": { "vendor": { name: "x" } } } });
    values::merge(&mut device, given.as_object().expect("object"));
    let fault = check_fit(&device).expect_err(name);
    assert!(fault.message.contains("verified"), "{}", fault.message);
  }
}

// ---------------------------------------------------------------------------
// Identifiers
// ---------------------------------------------------------------------------

/// What belongs to one phone only.
fn identifiers(device: &Object) -> Vec<String> {
  let mut all = Vec::new();
  for path in [
    "identity.serial",
    "identity.android_id",
    "sim.imei",
    "sim.imsi",
    "sim.iccid",
    "network.wifi.mac_address",
    "network.wifi.bssid",
    "bluetooth.address",
  ] {
    match get(device, path) {
      Some(Value::Array(many)) => all.extend(many.iter().map(|v| format!("{path} {v}"))),
      Some(one) => all.push(format!("{path} {one}")),
      None => {}
    }
  }
  all
}

#[test]
fn two_phones_never_share_an_identifier() {
  let (_folder, phones) = open();
  let mut seen = HashSet::new();
  for _ in 0..40 {
    for model in ["google-pixel-8", "samsung-galaxy-s23"] {
      let device = make(&phones, model, "US").device();
      for identifier in identifiers(&device) {
        assert!(seen.insert(identifier.clone()), "{identifier}");
      }
    }
  }
}

#[test]
fn identifiers_have_the_form_of_their_maker_and_country() {
  let (_folder, phones) = open();
  for (model, country) in [
    ("google-pixel-8", "GB"),
    ("samsung-galaxy-s23", "DE"),
    ("google-pixel-9", "US"),
  ] {
    let record = make(&phones, model, country);
    let (facts, device) = (record.facts(), record.device());
    let imeis = device["sim"]["imei"].as_array().expect("imei");
    assert_eq!(imeis.len(), 2);
    for imei in imeis {
      let imei = imei.as_str().expect("text");
      assert!(imei.len() == 15 && has_check_digit(imei), "{imei}");
      assert!(facts.imei_types.iter().any(|kind| imei.starts_with(kind)));
    }
    assert!(has_check_digit(text(&device, "sim.iccid")));
    assert!(text(&device, "sim.imsi").starts_with(text(&device, "sim.operator")));
    assert_eq!(text(&device, "sim.country"), country.to_lowercase());
    assert!(text(&device, "region.locale").ends_with(country));
    for path in ["network.wifi.mac_address", "bluetooth.address"] {
      let address = text(&device, path);
      assert!(
        facts
          .prefixes()
          .iter()
          .any(|prefix| address.starts_with(prefix)),
        "{address}"
      );
    }
    let number = text(&device, "sim.number");
    assert!(number.starts_with('+'), "{number}");
  }
}

#[test]
fn new_identifiers_leave_nothing_of_the_old_ones() {
  let (_folder, phones) = open();
  let phone = make(&phones, "google-pixel-8", "DE");
  let mine = json!({ "identity": { "serial": "MINE" }, "battery": { "percent": 7 } });
  let before = phones
    .change(&phone.id, &object(mine))
    .expect("change")
    .device();
  let after = phones.renew(&phone.id).expect("renew");
  let device = after.device();
  let old: HashSet<String> = identifiers(&before).into_iter().collect();
  assert!(identifiers(&device).iter().all(|new| !old.contains(new)));
  // What is no identifier stays as the person wants it, in the same country.
  assert_eq!(device["battery"]["percent"], 7);
  assert_eq!(
    (after.country.as_str(), text(&device, "sim.operator")),
    ("DE", text(&before, "sim.operator"))
  );
}

// ---------------------------------------------------------------------------
// Changes
// ---------------------------------------------------------------------------

#[test]
fn a_change_survives_a_restart_and_null_brings_the_own_value_back() {
  let (folder, phones) = open();
  let phone = make(&phones, "google-pixel-8", "DE");
  let own = phone.device();
  let change = json!({
    "battery": { "percent": 5 },
    "files": [{ "path": "/sdcard/Download/a.txt", "text": "hello" }],
  });
  phones.change(&phone.id, &object(change)).expect("change");
  phones.rename(&phone.id, " Work ").expect("rename");

  let again = Phones::open(folder.path());
  assert_eq!(again.warning(), None);
  let found = again.find(&phone.id).expect("phone");
  assert_eq!(found.title(), "Work");
  let mut changed = values::paths(&found.changes);
  changed.sort();
  assert_eq!(changed, ["battery.percent", "files"]);
  assert_eq!(found.device()["battery"]["percent"], 5);
  // All else is what it was.
  let news = values::differences(&own, &found.device());
  assert_eq!(news, ["battery.percent", "battery.voltage_mv", "files"]);

  let back = json!({ "battery": { "percent": null }, "files": null });
  let back = again.change(&phone.id, &object(back)).expect("back");
  assert_eq!(back.device(), own);
  again.rename(&phone.id, "").expect("name");
  assert_eq!(
    again.find(&phone.id).expect("phone").title(),
    "Google Pixel 8"
  );
}

#[test]
fn values_follow_until_somebody_changes_them_too() {
  let (_folder, phones) = open();
  let id = make(&phones, "google-pixel-8", "DE").id;
  let change = |value: Value| phones.change(&id, &object(value)).expect("change").device();

  let device = change(json!({ "build": { "incremental": "999" } }));
  assert!(text(&device, "build.fingerprint").contains("/999:user/"));
  let device = change(json!({ "build": { "id": "AP2A.240905.003" } }));
  assert_eq!(text(&device, "build.display"), "AP2A.240905.003");

  let other = "google/shiba/shiba:14/UD1A.230803.041/10808477:user/release-keys";
  let build = json!({ "incremental": null, "id": null, "fingerprint": other });
  let device = change(json!({ "build": build }));
  assert_eq!(text(&device, "build.id"), "UD1A.230803.041");
  assert_eq!(text(&device, "build.incremental"), "10808477");
  change(json!({ "build": { "fingerprint": null } }));

  let device = change(json!({ "battery": { "plugged": "usb", "percent": 100 } }));
  assert_eq!(text(&device, "battery.status"), "full");
  let device = change(json!({ "battery": { "percent": 50 } }));
  assert_eq!(text(&device, "battery.status"), "charging");
  assert!(number(&device, "battery.current_ma") > 0.0);
}

#[test]
fn the_network_and_the_sim_agree() {
  let (_folder, phones) = open();
  let id = make(&phones, "google-pixel-8", "DE").id;
  let change = |value: Value| phones.change(&id, &object(value));

  let device = change(json!({ "network": { "kind": "mobile" } }))
    .expect("mobile")
    .device();
  assert_eq!(device["network"]["is_metered"], true);
  let address = device["network"]["addresses"][0].as_str().expect("address");
  assert!(address.starts_with("10."), "{address}");

  // Without a card there is no mobile network.
  let absent = change(json!({ "sim": { "state": "absent" } })).expect_err("no card");
  assert_eq!(
    (absent.kind, absent.path.as_deref()),
    (FailureKind::Invalid, Some("network.kind"))
  );
  let device = change(json!({ "sim": { "state": "absent" }, "network": { "kind": null } }));
  let device = device.expect("absent").device();
  assert!(!values::has(&device, "sim.imsi") && values::has(&device, "sim.imei"));

  let polish = json!({ "sim": { "state": null, "operator": "26006" } });
  let device = change(polish).expect("operator").device();
  assert_eq!(text(&device, "sim.operator_name"), "PLAY");
  assert_eq!(text(&device, "sim.country"), "pl");
  assert!(text(&device, "sim.imsi").starts_with("26006"));
  assert_eq!(text(&device, "network.mobile.cell.mnc"), "06");
}

#[test]
fn a_wrong_value_changes_nothing_and_is_named() {
  let (_folder, phones) = open();
  let phone = make(&phones, "google-pixel-8", "DE");
  for (value, path) in [
    (
      json!({ "battery": { "percent": 101, "cycles": 3 } }),
      "battery.percent",
    ),
    (
      json!({ "sim": { "imei": ["490154203237519"] } }),
      "sim.imei[0]",
    ),
    (
      json!({ "memory": { "storage_free_bytes": 900_000_000_000_u64 } }),
      "memory.storage_free_bytes",
    ),
    (
      json!({ "screen": { "refresh_rate": 75 } }),
      "screen.refresh_rate",
    ),
    (
      json!({ "web": { "browser_version": "1" } }),
      "web.browser_version",
    ),
    (
      json!({ "build": { "fingerprint": "google/shiba" } }),
      "build.fingerprint",
    ),
    (
      json!({ "build": { "id": "A", "fingerprint": "a/b/c:14/B/1:user/release-keys" } }),
      "build.fingerprint",
    ),
    (
      json!({ "build": { "properties": { "vendor": { "ro.product.model": "X" } } } }),
      "build.properties.vendor",
    ),
    (
      json!({ "settings": { "secure": { "android_id": "1" } } }),
      "settings.secure",
    ),
  ] {
    let failure = phones.change(&phone.id, &object(value)).expect_err(path);
    assert_eq!(failure.path.as_deref(), Some(path));
  }
  assert_eq!(phones.find(&phone.id).expect("phone"), phone);
}

// ---------------------------------------------------------------------------
// Countries, routes and copies
// ---------------------------------------------------------------------------

#[test]
fn another_country_brings_all_that_belongs_to_it() {
  let (_folder, phones) = open();
  let phone = make(&phones, "google-pixel-8", "DE");
  let before = phone.device();
  let moved = phones
    .set_country(&phone.id, "JP", Some("44010"), false)
    .expect("country");
  let device = moved.device();
  assert_eq!(moved.country, "JP");
  assert_eq!(text(&device, "region.time_zone"), "Asia/Tokyo");
  assert_eq!(text(&device, "region.locale"), "ja-JP");
  assert_eq!(text(&device, "sim.operator_name"), "NTT DOCOMO");
  assert_eq!(text(&device, "network.mobile.cell.mcc"), "440");
  assert!((number(&device, "place.latitude") - 35.65).abs() < 0.1);
  // It is the same phone.
  for path in [
    "identity.serial",
    "identity.android_id",
    "sim.imei",
    "network.wifi.mac_address",
  ] {
    assert_eq!(get(&device, path), get(&before, path), "{path}");
  }
  let stays = phones
    .set_country(&phone.id, "PL", None, true)
    .expect("country")
    .device();
  assert_eq!(get(&stays, "place"), get(&device, "place"));
  assert_eq!(text(&stays, "sim.country"), "pl");
  assert!(
    phones
      .set_country(&phone.id, "PL", Some("44010"), false)
      .is_err()
  );
  assert!(phones.set_country(&phone.id, "XX", None, false).is_err());
}

#[test]
fn a_phone_that_follows_its_route_keeps_what_the_person_changed() {
  let (_folder, phones) = open();
  let phone = make(&phones, "google-pixel-8", "DE");
  let english = json!({ "region": { "locale": "en-US" } });
  phones.change(&phone.id, &object(english)).expect("change");
  let exit = Exit {
    country: "US".into(),
    time_zone: Some("America/Chicago".into()),
    latitude: Some(41.88),
    longitude: Some(-87.63),
  };
  let device = phones.follow(&phone.id, &exit).expect("follow").device();
  assert_eq!(text(&device, "region.time_zone"), "America/Chicago");
  assert_eq!(text(&device, "region.locale"), "en-US");
  assert_eq!(text(&device, "sim.country"), "us");
  assert!((number(&device, "place.longitude") + 87.63).abs() < 0.05);
}

#[test]
fn a_copy_has_the_changes_and_identifiers_of_its_own() {
  let (_folder, phones) = open();
  let phone = make(&phones, "google-pixel-8", "DE");
  let mine = json!({ "battery": { "percent": 9 }, "sim": { "operator": "26201", "imsi": "262011234567890" } });
  phones.change(&phone.id, &object(mine)).expect("change");
  let copy = phones.duplicate(&phone.id).expect("copy");
  assert_eq!(copy.title(), "Google Pixel 8 2");
  assert_eq!(copy.device()["battery"]["percent"], 9);
  let first = phones.find(&phone.id).expect("first").device();
  let old: HashSet<String> = identifiers(&first).into_iter().collect();
  assert!(
    identifiers(&copy.device())
      .iter()
      .all(|new| !old.contains(new))
  );
}

#[test]
fn there_is_a_phone_from_the_start_and_the_file_survives_damage() {
  let (folder, phones) = open();
  let first = phones.first().expect("first");
  assert_eq!(phones.first().expect("again").id, first.id);
  assert_eq!(phones.list().len(), 1);
  let second = make(&phones, "google-pixel-9", "FR");
  let route = Route::Route {
    route_id: "r1".into(),
  };
  phones.set_route(&second.id, route, true).expect("route");
  assert_eq!(phones.users_of("r1"), ["Google Pixel 9"]);

  std::fs::write(folder.path().join(FILE_NAME), "{ broken").expect("write");
  let again = Phones::open(folder.path());
  assert!(
    again
      .warning()
      .is_some_and(|text| text.contains("recovered"))
  );
  assert!(again.find(&first.id).is_ok());
}

#[test]
fn a_phone_that_ran_for_weeks_was_started_again() {
  let (_folder, phones) = open();
  let phone = make(&phones, "google-pixel-8", "DE");
  let started = |phones: &Phones| {
    let device = phones.find(&phone.id).expect("phone").device();
    number(&device, "clock.started_at")
  };
  let first = started(&phones);
  phones.restart_if_old(&phone.id).expect("young");
  assert_eq!(started(&phones), first);
  let old = json!({ "clock": { "started_at": 1_000 } });
  phones.change(&phone.id, &object(old)).expect("change");
  phones.restart_if_old(&phone.id).expect("wanted");
  // A person wants it so.
  assert_eq!(started(&phones), 1_000.0);
}
