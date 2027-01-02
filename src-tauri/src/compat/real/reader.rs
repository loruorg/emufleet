//! What an app reads from its phone, compared with the phone. `tests/apps/reader` is the app: it asks the classes, the
//! files and the programs that apps ask, and answers with the paths and the units of the phone.

use std::collections::BTreeSet;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde_json::{Map, Value, json};

use super::{MAKERS, engine, folder, is_same, not_supported, shell};
use crate::compat::engine::Engine;
use crate::compat::model::App;
use crate::phones::catalog::Model;
use crate::phones::store::Wanted;
use crate::phones::values;

const FACTS: &str = "/sdcard/Android/data/com.emufleet.reader/files/facts.json";

/// What Android asks the person for before an app may read it.
const PERMISSIONS: [&str; 11] = [
  "ACCESS_COARSE_LOCATION",
  "ACCESS_FINE_LOCATION",
  "BLUETOOTH_CONNECT",
  "CAMERA",
  "QUERY_ALL_PACKAGES",
  "READ_CALENDAR",
  "READ_CALL_LOG",
  "READ_CONTACTS",
  "READ_PHONE_NUMBERS",
  "READ_PHONE_STATE",
  "READ_SMS",
];

/// Android tells these numbers to no app of a store.
const SECRET: [&str; 4] = ["identity.serial", "sim.imei", "sim.imsi", "sim.iccid"];

/// Android shows these addresses to no app, and gives this one in their place.
const ADDRESSES: [&str; 2] = ["network.wifi.mac_address", "bluetooth.address"];
const NO_ADDRESS: &str = "02:00:00:00:00:00";

/// The answers of the app, asked now.
async fn facts(engine: &Engine, app: &App) -> Map<String, Value> {
  let gone = shell(engine, app, &format!("rm -f {FACTS}")).await;
  gone.unwrap_or_else(|why| panic!("{why} {:?}", engine.app(&app.id)));
  // The first use of the contacts makes a database, and a busy disk can take long for it.
  let end = Instant::now() + Duration::from_secs(180);
  loop {
    let said = shell(engine, app, &format!("cat {FACTS}")).await;
    let said = said.unwrap_or_else(|why| panic!("{why} {:?}", engine.app(&app.id)));
    let said: Value = serde_json::from_str(&said).expect("json");
    if said["code"] == 0 {
      let text = said["output"].as_str().expect("output");
      return serde_json::from_str(text).expect("facts");
    }
    if Instant::now() > end {
      let log = shell(engine, app, "logcat -d -t 60; ps -T").await;
      panic!("the app wrote no facts: {said} {log:?}");
    }
    tokio::time::sleep(Duration::from_millis(200)).await;
  }
}

/// The entry of `all` with the same values under `names`.
fn entry<'a>(all: &'a Value, one: &Value, names: &[&str]) -> Option<&'a Value> {
  let mut all = all.as_array()?.iter();
  all.find(|other| names.iter().all(|name| other[name] == one[name]))
}

/// Each entry of a list that the app reads in another way, found by `names`.
fn list(path: &str, given: &Value, read: &Value, names: &[&str]) -> Vec<String> {
  let mut wrong = Vec::new();
  for one in given.as_array().into_iter().flatten() {
    let name = names
      .iter()
      .map(|name| one[name].to_string())
      .collect::<Vec<_>>()
      .join(" ");
    let Some(read) = entry(read, one, names) else {
      wrong.push(format!("{path} {name}: missing"));
      continue;
    };
    for (key, value) in one.as_object().into_iter().flatten() {
      if let Some(seen) = read.get(key)
        && !is_same(value, seen)
      {
        wrong.push(format!("{path} {name} {key}: {value} -> {seen}"));
      }
    }
  }
  for one in read.as_array().into_iter().flatten() {
    if entry(given, one, names).is_none() {
      wrong.push(format!("{path}: {one} is not on the phone"));
    }
  }
  wrong
}

/// The list of the sensors, and the first values that each one sends, with the noise that it has.
fn sensors(given: &Value, read: &Value) -> Vec<String> {
  const NAMES: [&str; 3] = ["type", "name", "is_wake_up"];
  // Android asks the person before an app gets the steps or the heart rate.
  const ASKED: [&str; 2] = ["android.sensor.step", "android.sensor.heart"];
  let mut facts = given.clone();
  for one in facts.as_array_mut().into_iter().flatten() {
    one.as_object_mut().expect("sensor").remove("values");
  }
  let mut wrong = list("sensors", &facts, read, &NAMES);
  for one in given.as_array().into_iter().flatten() {
    let kind = one["type"].as_str().unwrap_or_default();
    let values = one["values"].as_array().map_or(&[][..], Vec::as_slice);
    if values.is_empty() || ASKED.iter().any(|asked| kind.starts_with(asked)) {
      continue;
    }
    let sent = entry(read, one, &NAMES).and_then(|read| read["values"].as_array());
    let most = |value: &Value| {
      let noise = one["noise"].as_f64().unwrap_or_default();
      (noise * 6.0).max(value.as_f64().unwrap_or_default().abs() * 1e-5)
    };
    let fits = sent.is_some_and(|sent| {
      sent.len() >= values.len() && values.iter().zip(sent).all(|(a, b)| close(a, b, most(a)))
    });
    if !fits {
      wrong.push(format!(
        "sensors {} sends {sent:?} and has {values:?}",
        one["name"]
      ));
    }
  }
  wrong
}

/// A feature with `false` is one that the phone does not have.
fn features(given: &Value, read: &Value) -> Vec<String> {
  let (given, read) = (given.as_object(), read.as_object());
  let (Some(given), Some(read)) = (given, read) else {
    return vec!["features: no list".to_string()];
  };
  let wanted = given.iter().filter_map(|(name, value)| {
    let seen = read.get(name).unwrap_or(&Value::Bool(false));
    (!is_same(value, seen)).then(|| format!("features {name}: {value} -> {seen}"))
  });
  let more = read
    .iter()
    .filter(|(name, _)| !given.contains_key(*name))
    .map(|(name, value)| format!("features {name}: {value} is not on the phone"));
  wanted.chain(more).collect()
}

/// The apps of the phone. Beside them an app sees itself and the parts of Android that each phone has.
fn apps(given: &Value, read: &Value) -> Vec<String> {
  const PARTS: [&str; 3] = [
    "com.android.",
    "com.google.android.webview",
    "com.emufleet.reader",
  ];
  let mut wrong = list("apps", given, read, &["package"]);
  wrong.retain(|miss| {
    let is_part = |part: &str| miss.contains(&format!("\"package\":\"{part}"));
    let is_android = miss.contains("\"package\":\"android\"");
    !miss.ends_with("is not on the phone")
      || !(is_android || PARTS.iter().any(|part| is_part(part)))
  });
  wrong
}

/// Two partitions can have one name. Then one of them wins.
fn properties(given: &Value, read: &Value) -> Vec<String> {
  let parts: Vec<_> = given
    .as_object()
    .into_iter()
    .flat_map(|parts| parts.values())
    .filter_map(Value::as_object)
    .collect();
  let mut wrong = Vec::new();
  for name in parts.iter().flat_map(|part| part.keys()) {
    let seen = &read[name];
    if !parts.iter().any(|part| part.get(name) == Some(seen)) {
      wrong.push(format!("build.properties {name}: {seen}"));
    }
  }
  wrong.sort();
  wrong.dedup();
  wrong
}

fn close(given: &Value, read: &Value, most: f64) -> bool {
  let (given, read) = (given.as_f64(), read.as_f64());
  given
    .zip(read)
    .is_some_and(|(given, read)| (given - read).abs() <= most)
}

/// Each provider of the phone, and the one that only listens to the others.
fn providers(given: &Value, read: &Value) -> bool {
  let name = |all: &Value| -> BTreeSet<String> {
    let all = all.as_array().into_iter().flatten();
    all
      .filter_map(|one| Some(one.as_str()?.to_string()))
      .collect()
  };
  let (mut given, read) = (name(given), name(read));
  given.insert("passive".to_string());
  given == read
}

/// The networks around, with the one that the phone is connected to.
fn around(wifi: &Value) -> Value {
  let mut all = wifi["nearby"].as_array().cloned().unwrap_or_default();
  all.push(wifi.clone());
  Value::Array(all)
}

/// Each app gets a number of its own, made from that of the phone.
fn is_own_number(given: &Value, read: &Value) -> bool {
  let is_hex = |text: &str| text.len() == 16 && text.bytes().all(|b| b.is_ascii_hexdigit());
  given != read && read.as_str().is_some_and(is_hex)
}

/// The network names a caller without the spaces that a person writes.
fn with_plain_numbers(entries: &Value) -> Value {
  let mut entries = entries.clone();
  for one in entries.as_array_mut().into_iter().flatten() {
    let number = one["number"].as_str().unwrap_or_default();
    one["number"] = json!(number.replace(' ', ""));
  }
  entries
}

/// Android lists a codec once for each of its names.
fn with_aliases(codecs: &Value) -> Value {
  let codecs = codecs.as_array().into_iter().flatten();
  let names = |codec: &Value| {
    let aliases = codec["aliases"].as_array().cloned().unwrap_or_default();
    std::iter::once(codec["name"].clone()).chain(aliases)
  };
  let all = codecs.flat_map(|codec| {
    names(codec).map(|name| {
      let mut one = codec.clone();
      one["name"] = name;
      one
    })
  });
  Value::Array(all.collect())
}

/// The types of the phone. `armeabi` is the old name of the 32-bit one, and Android adds it.
fn types(given: &Value) -> Value {
  let mut all = given.as_array().cloned().unwrap_or_default();
  if all.iter().any(|one| one == "armeabi-v7a") {
    all.push(json!("armeabi"));
  }
  Value::Array(all)
}

/// What the app reads at `path` that is not what the phone has.
fn wrong(phone: &Map<String, Value>, path: &str, way: &str, read: &Value) -> Vec<String> {
  if way == "start" {
    return vec![format!("{path} cannot be read: {read}")];
  }
  let wifi = &phone["network"]["wifi"];
  if path == "network.wifi.nearby" {
    return list(path, &around(wifi), read, &["bssid"]);
  }
  if path.starts_with("network.wifi.") && phone["network"]["kind"] != "wifi" {
    // Not connected: the app gets no value of a network.
    return Vec::new();
  }
  let count;
  let given = if path == "processor.count" {
    let cores = phone["processor"]["cores"].as_array().map_or(0, Vec::len);
    count = json!(cores);
    &count
  } else {
    match values::get(phone, path) {
      Some(given) => given,
      // The phone says nothing of it.
      None => return Vec::new(),
    }
  };
  let fits = match path {
    "sensors" => return sensors(given, read),
    "contacts" => return list(path, given, read, &["name"]),
    "messages" | "calls" => return list(path, &with_plain_numbers(given), read, &["at"]),
    "calendar" => return list(path, given, read, &["title"]),
    "codecs" => return list(path, &with_aliases(given), read, &["name"]),
    "apps" => return apps(given, read),
    "features" => return features(given, read),
    "build.properties" => return properties(given, read),
    "sim.imei" if phone["sim"]["slots"] == 0 => read.is_null(),
    // BareAPK says 1 for a tablet without a modem. All other questions about a SIM get the right answer there.
    "sim.slots" if given == 0 => read == 0 || read == 1,
    path if SECRET.contains(&path) => read["error"] == "SecurityException",
    path if ADDRESSES.contains(&path) => way == "settings" || read == NO_ADDRESS,
    "processor.abis" => &types(given) == read,
    "identity.android_id" => is_own_number(given, read),
    "place.providers" => providers(given, read),
    // The time between two questions.
    "clock.started_at" => close(given, read, 3_000.0),
    "place.latitude" | "place.longitude" => close(given, read, 1e-6),
    _ => is_same(given, read),
  };
  if fits {
    return Vec::new();
  }
  vec![format!("{path} by {way}: {given} -> {read}")]
}

/// The phone without what it can do and BareAPK cannot: codecs and their types, extensions, and limits over
/// those of BareAPK. An app does not see them, because it would use them.
fn without_missing(mut device: Map<String, Value>, open: &[String]) -> Map<String, Value> {
  let is_there = |list: &str, name: &str| !open.contains(&format!("graphics.{list}[{name:?}]"));
  for list in ["extensions", "egl_extensions"] {
    let all = device["graphics"][list].as_array_mut();
    all
      .expect("extensions")
      .retain(|name| is_there(list, name.as_str().unwrap_or_default()));
  }
  let codecs = device["codecs"].as_array_mut().expect("codecs");
  codecs.retain_mut(|codec| {
    let path = format!("codecs[{:?}]", codec["name"].as_str().unwrap_or_default());
    let types = codec["types"].as_array_mut().expect("types");
    types.retain(|kind| {
      !open.contains(&format!(
        "{path}.types[{:?}]",
        kind.as_str().unwrap_or_default()
      ))
    });
    !open.contains(&path)
  });
  // A phone is no better at Vulkan and OpenGL than the card of this computer.
  const OF_CARD: [&str; 2] = ["android.hardware.vulkan.", "android.hardware.opengles."];
  let features = device["features"].as_object_mut().expect("features");
  features.retain(|name, _| {
    let is_of_card = OF_CARD.iter().any(|start| name.starts_with(start));
    !is_of_card || !open.contains(&format!("features[{name:?}]"))
  });
  let limits = device["graphics"]["limits"].as_object_mut();
  limits
    .expect("limits")
    .retain(|name, _| is_there("limits", name));
  device
}

/// Where EmuFleet tells the person something else than BareAPK about what apps can see.
fn marks(open: &[String], unseen: &[String]) -> Vec<String> {
  // A single extension or codec has no mark of its own.
  let hidden = open
    .iter()
    .filter(|path| values::GROUPS.contains(path) && !unseen.contains(path));
  let shown = unseen
    .iter()
    .filter(|path| values::GROUPS.contains(path) && !open.contains(path));
  hidden
    .map(|path| format!("{path} has no mark, and BareAPK does not show it"))
    .chain(shown.map(|path| format!("{path} has the mark, and BareAPK shows it")))
    .collect()
}

/// The parts of an answer that name BareAPK.
fn named(read: &Value) -> String {
  let is_named = |one: &String| one.to_lowercase().contains("bareapk");
  let parts: Vec<String> = match read {
    Value::Array(all) => all.iter().map(Value::to_string).collect(),
    Value::Object(all) => all
      .iter()
      .map(|(name, value)| format!("{name}: {value}"))
      .collect(),
    one => vec![one.to_string()],
  };
  let parts: Vec<String> = parts.into_iter().filter(is_named).collect();
  parts.join(", ")
}

async fn compare(engine: &Engine, app: &App, out: &Path, when: &str) -> Vec<String> {
  let phone = engine.phone(&app.phone_id).expect("phone");
  let facts = facts(engine, app).await;
  let mut all = Vec::new();
  let answer = engine.act(&app.id, "get_device", json!({})).await;
  let open = not_supported(&answer.expect("get_device"));
  let name = format!("{} {when}.json", phone.model_id).replace(' ', "-");
  let read = json!({ "answers": facts, "not_supported": open });
  let read = serde_json::to_string_pretty(&read).expect("json");
  std::fs::write(out.join(name), read).expect("write");
  all.extend(marks(&open, &phone.unseen));
  let device = without_missing(phone.device, &open);
  let (mut asked, mut later) = (0, 0);
  for (path, ways) in &facts {
    if values::is_listed(&open, path) {
      later += 1;
      continue;
    }
    for (way, read) in ways.as_object().into_iter().flatten() {
      asked += 1;
      if read.to_string().to_lowercase().contains("bareapk") {
        all.push(format!("{path} by {way} names BareAPK: {}", named(read)));
      }
      all.extend(wrong(&device, path, way, read));
    }
  }
  println!(
    "{} {when}: {asked} questions, {} differences, {later} values that BareAPK does not show yet",
    phone.model_id,
    all.len()
  );
  let line = |miss| format!("{} {when}: {miss}", phone.model_id);
  all.into_iter().map(line).collect()
}

/// Live changes of a phone with an open app.
fn change(phone: &Map<String, Value>) -> Map<String, Value> {
  let mut sensors = phone["sensors"].clone();
  for one in sensors.as_array_mut().into_iter().flatten() {
    if one["type"] == "android.sensor.light" {
      one["values"] = json!([820]);
    }
  }
  // One app comes, and one goes.
  let mut apps = phone["apps"].as_array().cloned().unwrap_or_default();
  apps.retain(|app| app["package"] != "com.android.printspooler");
  apps.push(json!({
    "package": "org.example.notes",
    "name": "Notes",
    "version_name": "2.1",
    "version_code": 21,
    "installed_at": 1_704_362_400_000_i64,
    "updated_at": 1_704_448_800_000_i64,
  }));
  let change = json!({
    "battery": { "percent": 11, "plugged": "usb" },
    "place": { "latitude": 48.137, "longitude": 11.575, "speed": 3.5, "bearing": 90 },
    "network": { "kind": "mobile", "mobile": { "signal_dbm": -101 } },
    "region": { "locale": "fr-FR", "time_zone": "Europe/Paris" },
    "screen": { "brightness": 200 },
    "sensors": sensors,
    "audio": { "volumes": { "music": 3 } },
    "apps": apps,
    "contacts": [
      { "name": "Ada Example", "numbers": ["+1 555 555 0101"], "emails": ["ada@example.org"] },
      { "name": "Ben Example", "numbers": ["+1 555 555 0102", "+1 555 555 0103"] },
    ],
    "messages": [
      { "number": "+1 555 555 0101", "text": "Dinner tonight?", "at": 1_704_448_800_000_i64, "is_read": false },
      { "number": "+1 555 555 0101", "text": "Yes, at 8.", "at": 1_704_448_860_000_i64, "is_sent": true },
    ],
    "calls": [
      { "number": "+1 555 555 0102", "at": 1_704_362_400_000_i64, "seconds": 75, "kind": "outgoing" },
      { "number": "+1 555 555 0199", "at": 1_704_362_500_000_i64, "kind": "missed" },
    ],
    "calendar": [
      { "title": "Lunch", "starts_at": 1_704_452_400_000_i64, "ends_at": 1_704_456_000_000_i64, "place": "Moon Cafe" },
    ],
  });
  change.as_object().expect("object").clone()
}

fn text(failure: impl std::fmt::Display) -> String {
  failure.to_string()
}

/// What the app reads on a phone of this model, and for a few models after a change too.
async fn read_on(
  engine: &Arc<Engine>,
  apk: &Path,
  model: &str,
  out: &Path,
) -> Result<Vec<String>, String> {
  let wanted = Wanted {
    model: model.into(),
    country: Some("DE".into()),
    ..Wanted::default()
  };
  let phone = engine.create_phone(wanted).await.map_err(text)?;
  let added = engine.add(vec![apk.to_path_buf()], true, Some(phone.id.clone()));
  let app = added.await.map_err(text)?.app;
  engine.open(&app.id).await.map_err(text)?;
  let grant = |name: &&str| format!("pm grant {} android.permission.{name}", app.package);
  let grants: Vec<_> = PERMISSIONS.iter().map(grant).collect();
  let granted = shell(engine, &app, &grants.join("; ")).await;
  granted.expect("grant");
  let mut all = compare(engine, &app, out, "at the start").await;
  if MAKERS.contains(&model) {
    let changed = engine.change_phone(&phone.id, change(&phone.device)).await;
    let waiting = changed.map_err(text)?.waiting;
    if !waiting.is_empty() {
      all.push(format!("{model}: {waiting:?} do not reach the open app"));
    }
    all.extend(compare(engine, &app, out, "after a change").await);
  }
  engine.close(&app.id).await.map_err(text)?;
  Ok(all)
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs BareAPK, its Android files, the reader app and a display"]
async fn an_app_reads_the_values_of_its_phone() {
  let (engine, out) = engine("reader");
  let apk = folder("EMUFLEET_TEST_READER").join("reader.apk");
  let mut all = Vec::new();
  for Model { id, .. } in Model::all() {
    match read_on(&engine, &apk, id, &out).await {
      Ok(more) => all.extend(more),
      Err(failure) => all.push(format!("{id}: {failure}")),
    }
  }
  engine.shut_down();
  std::fs::write(out.join("differences.txt"), all.join("\n")).expect("write");
  println!("{}", all.join("\n"));
  assert!(all.is_empty(), "{} answers differ", all.len());
}
