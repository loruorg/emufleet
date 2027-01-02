//! The values of a phone as one JSON object, with the names of BareAPK.
//!
//! `device.schema.json` is BareAPK's own description of the object and is the
//! only list of names, units and limits.
//!
//! A path names a value: `battery.percent`. A map with free names, such as
//! `features`, and a list are one value, so nothing below them has a path.

use regex::Regex;
use serde_json::{Map, Value, json};
use std::collections::HashMap;
use std::sync::{LazyLock, Mutex, PoisonError};

/// A JSON object.
pub type Object = Map<String, Value>;

static SCHEMA: LazyLock<Value> = LazyLock::new(|| {
  let text = include_str!("device.schema.json");
  let mut schema: Value = serde_json::from_str(text).expect("the schema is JSON");
  let groups = schema["properties"].as_object_mut().expect("groups");
  // BareAPK plays a track for each app alone. A phone moves as one.
  if let Some(place) = groups["place"]["properties"].as_object_mut() {
    place.remove("route");
  }
  // The browser that draws the pages knows its own version.
  if let Some(web) = groups["web"]["properties"].as_object_mut() {
    web.remove("browser_version");
  }
  schema
});

/// Every group of a phone.
pub static GROUPS: LazyLock<Vec<String>> = LazyLock::new(|| {
  let groups = SCHEMA["properties"].as_object().into_iter().flatten();
  groups.map(|(name, _)| name.clone()).collect()
});

/// Paths that change in an open app.
pub static LIVE: LazyLock<Vec<String>> = LazyLock::new(|| {
  let paths = SCHEMA["x-live"].as_array().into_iter().flatten();
  paths
    .filter_map(Value::as_str)
    .map(str::to_string)
    .collect()
});

/// A value that is not as it must be.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fault {
  pub path: String,
  pub message: String,
}

impl Fault {
  pub fn new(path: &str, message: impl AsRef<str>) -> Self {
    Self {
      path: path.to_string(),
      message: format!("{path} {}", message.as_ref()),
    }
  }
}

/// Check a whole phone.
pub fn check(device: &Object) -> Result<(), Fault> {
  check_object(&SCHEMA, device, "", false)
}

/// Check a change of a phone: `null` takes a value back.
pub fn check_change(change: &Object) -> Result<(), Fault> {
  check_object(&SCHEMA, change, "", true)
}

fn below(path: &str, name: &str) -> String {
  if path.is_empty() {
    name.to_string()
  } else {
    format!("{path}.{name}")
  }
}

fn check_object(
  schema: &Value,
  object: &Object,
  path: &str,
  takes_null: bool,
) -> Result<(), Fault> {
  for (name, value) in object {
    let at = below(path, name);
    let known = schema["properties"].get(name);
    let Some(field) =
      known.or_else(|| schema.get("additionalProperties").filter(|s| s.is_object()))
    else {
      return Err(Fault::new(&at, "is not a value of a phone."));
    };
    if !(takes_null && value.is_null()) {
      check_value(field, value, &at, takes_null)?;
    }
  }
  let missing = |names: &Value| {
    let names = names.as_array().into_iter().flatten();
    names
      .filter_map(Value::as_str)
      .find(|name| !object.contains_key(*name))
      .map(str::to_string)
  };
  if let Some(name) = missing(&schema["required"]) {
    return Err(Fault::new(&below(path, &name), "is missing."));
  }
  if let Some(choices) = schema["oneOf"].as_array() {
    let fitting = choices.iter().filter(|c| missing(&c["required"]).is_none());
    if fitting.count() != 1 {
      let names: Vec<&str> = choices
        .iter()
        .filter_map(|choice| choice["required"][0].as_str())
        .collect();
      return Err(Fault::new(
        path,
        format!("needs one of these: {}.", names.join(", ")),
      ));
    }
  }
  Ok(())
}

fn type_of(value: &Value) -> &'static str {
  match value {
    Value::Null => "null",
    Value::Bool(_) => "boolean",
    Value::Number(number) if number.is_f64() => "number",
    Value::Number(_) => "integer",
    Value::String(_) => "string",
    Value::Array(_) => "array",
    Value::Object(_) => "object",
  }
}

/// A type as people say it.
fn words_for(kind: &str) -> &str {
  match kind {
    "boolean" => "true or false",
    "number" => "a number",
    "integer" => "a whole number",
    "string" => "a text",
    "array" => "a list",
    _ => "an object",
  }
}

fn check_value(schema: &Value, value: &Value, path: &str, takes_null: bool) -> Result<(), Fault> {
  let wanted: Vec<&str> = match &schema["type"] {
    Value::String(one) => vec![one],
    Value::Array(all) => all.iter().filter_map(Value::as_str).collect(),
    _ => Vec::new(),
  };
  let given = type_of(value);
  let fits = |kind: &&str| *kind == given || *kind == "number" && given == "integer";
  if !wanted.iter().any(fits) {
    let words: Vec<&str> = wanted.iter().map(|kind| words_for(kind)).collect();
    return Err(Fault::new(path, format!("must be {}.", words.join(" or "))));
  }
  match value {
    Value::Number(number) => check_number(schema, number.as_f64().unwrap_or(f64::NAN), path),
    Value::String(text) => check_text(schema, text, path),
    Value::Array(items) => {
      check_count(schema, items.len(), path)?;
      items.iter().enumerate().try_for_each(|(index, item)| {
        // A list is replaced as a whole, so nothing in it can be taken back.
        check_value(&schema["items"], item, &format!("{path}[{index}]"), false)
      })
    }
    Value::Object(object) => check_object(schema, object, path, takes_null),
    Value::Null | Value::Bool(_) => Ok(()),
  }
}

fn check_number(schema: &Value, number: f64, path: &str) -> Result<(), Fault> {
  let (low, high) = (schema["minimum"].as_f64(), schema["maximum"].as_f64());
  if low.is_none_or(|low| number >= low) && high.is_none_or(|high| number <= high) {
    return Ok(());
  }
  let limits = match (low, high) {
    (Some(low), Some(high)) => format!("{low} to {high}"),
    (Some(low), None) => format!("{low} or more"),
    (_, high) => format!("{} or less", high.unwrap_or_default()),
  };
  Err(Fault::new(
    path,
    format!("is {number}. It must be {limits}."),
  ))
}

fn check_text(schema: &Value, text: &str, path: &str) -> Result<(), Fault> {
  if let Some(choices) = schema["enum"].as_array()
    && !choices.iter().any(|choice| choice == text)
  {
    let names: Vec<&str> = choices.iter().filter_map(Value::as_str).collect();
    return Err(Fault::new(
      path,
      format!(
        "is {text:?}. It must be one of these: {}.",
        names.join(", ")
      ),
    ));
  }
  if let Some(pattern) = schema["pattern"].as_str()
    && !matches(pattern, text)
  {
    return Err(Fault::new(
      path,
      format!("is {text:?}, which has the wrong form."),
    ));
  }
  Ok(())
}

fn matches(pattern: &str, text: &str) -> bool {
  static KNOWN: LazyLock<Mutex<HashMap<String, Regex>>> = LazyLock::new(Mutex::default);
  let mut known = KNOWN.lock().unwrap_or_else(PoisonError::into_inner);
  known
    .entry(pattern.to_string())
    .or_insert_with(|| Regex::new(pattern).expect("a pattern of the schema"))
    .is_match(text)
}

fn check_count(schema: &Value, count: usize, path: &str) -> Result<(), Fault> {
  let limit = |name: &str| schema[name].as_u64().and_then(|n| usize::try_from(n).ok());
  if let Some(low) = limit("minItems").filter(|low| count < *low) {
    return Err(Fault::new(path, format!("needs {low} or more entries.")));
  }
  if let Some(high) = limit("maxItems").filter(|high| count > *high) {
    return Err(Fault::new(path, format!("takes {high} entries at most.")));
  }
  Ok(())
}

// ---------------------------------------------------------------------------
// Objects
// ---------------------------------------------------------------------------

/// Put `over` on `base`: objects field by field, the rest as a whole.
pub fn merge(base: &mut Object, over: &Object) {
  for (name, value) in over {
    match (base.get_mut(name), value) {
      (Some(Value::Object(below)), Value::Object(over)) => merge(below, over),
      (_, value) => {
        base.insert(name.clone(), value.clone());
      }
    }
  }
}

/// Put a change on the changes of before. `null` takes one away.
pub fn apply(changes: &mut Object, change: &Object) {
  for (name, value) in change {
    match value {
      Value::Null => {
        changes.remove(name);
      }
      Value::Object(change) => {
        let known = changes.entry(name).or_insert_with(|| json!({}));
        if !known.is_object() {
          *known = json!({});
        }
        if let Value::Object(known) = known {
          apply(known, change);
          if known.is_empty() {
            changes.remove(name);
          }
        }
      }
      value => {
        changes.insert(name.clone(), value.clone());
      }
    }
  }
}

/// The value at a path.
pub fn get<'a>(object: &'a Object, path: &str) -> Option<&'a Value> {
  let (first, rest) = path.split_once('.').unwrap_or((path, ""));
  let value = object.get(first)?;
  if rest.is_empty() {
    return Some(value);
  }
  get(value.as_object()?, rest)
}

pub fn has(object: &Object, path: &str) -> bool {
  get(object, path).is_some()
}

/// Set the value at a path, with the objects above it.
pub fn set(object: &mut Object, path: &str, value: Value) {
  match path.split_once('.') {
    None => {
      object.insert(path.to_string(), value);
    }
    Some((first, rest)) => {
      let below = object.entry(first).or_insert_with(|| json!({}));
      if let Value::Object(below) = below {
        set(below, rest, value);
      }
    }
  }
}

/// Make the value at a path the same as in another object.
pub fn copy(from: &Object, to: &mut Object, path: &str) {
  match get(from, path) {
    Some(value) => set(to, path, value.clone()),
    None => remove(to, path),
  }
}

fn remove(object: &mut Object, path: &str) {
  match path.split_once('.') {
    None => {
      object.remove(path);
    }
    Some((first, rest)) => {
      if let Some(Value::Object(below)) = object.get_mut(first) {
        remove(below, rest);
      }
    }
  }
}

/// True when `path` or something above it is in the list.
pub fn is_listed<T: AsRef<str>>(paths: &[T], path: &str) -> bool {
  paths.iter().any(|known| {
    path
      .strip_prefix(known.as_ref())
      .is_some_and(|rest| rest.is_empty() || rest.starts_with('.'))
  })
}

/// A node of the schema whose fields have names of their own.
fn has_fields(schema: &Value) -> bool {
  schema["properties"].is_object()
}

/// The path of each value in an object.
pub fn paths(object: &Object) -> Vec<String> {
  let mut all = Vec::new();
  collect(&SCHEMA, object, "", &mut all);
  all
}

fn collect(schema: &Value, object: &Object, path: &str, all: &mut Vec<String>) {
  for (name, value) in object {
    let (field, at) = (&schema["properties"][name], below(path, name));
    match value {
      Value::Object(inner) if has_fields(field) => collect(field, inner, &at, all),
      _ => all.push(at),
    }
  }
}

/// The paths whose values are not the same in two phones.
pub fn differences(before: &Object, after: &Object) -> Vec<String> {
  let mut all = paths(before);
  all.extend(paths(after));
  all.sort();
  all.dedup();
  all.retain(|path| get(before, path) != get(after, path));
  all
}

/// True when an open app can take the change of this value. In a list, such as the sensors, an app can take new values
/// of some fields, and everything else in the list stays as it was at its start.
pub fn is_live(before: &Object, after: &Object, path: &str) -> bool {
  if is_listed(&LIVE, path) {
    return true;
  }
  let fields: Vec<&str> = LIVE
    .iter()
    .filter_map(|live| live.strip_prefix(path)?.strip_prefix('.'))
    .collect();
  let lists = get(before, path)
    .and_then(Value::as_array)
    .zip(get(after, path).and_then(Value::as_array));
  let Some((before, after)) = lists.filter(|_| !fields.is_empty()) else {
    return false;
  };
  let fixed = |entry: &Value| {
    let mut entry = entry.clone();
    if let Some(entry) = entry.as_object_mut() {
      entry.retain(|name, _| !fields.contains(&name.as_str()));
    }
    entry
  };
  before.iter().map(fixed).eq(after.iter().map(fixed))
}

/// What `set_device` needs to bring an app from one phone to another, for
/// these paths. A value that is gone is `null`.
pub fn patch(after: &Object, paths: &[String]) -> Object {
  let mut patch = Object::new();
  for path in paths {
    let value = get(after, path).cloned().unwrap_or(Value::Null);
    set(&mut patch, path, value);
  }
  patch
}

#[cfg(test)]
mod tests {
  use super::*;

  fn object(value: Value) -> Object {
    value.as_object().expect("object").clone()
  }

  fn fault(value: Value) -> Fault {
    check_change(&object(value)).expect_err("a fault")
  }

  #[test]
  fn a_wrong_value_is_named_with_its_path_and_limits() {
    let over = fault(json!({ "battery": { "percent": 140 } }));
    assert_eq!(over.path, "battery.percent");
    assert_eq!(over.message, "battery.percent is 140. It must be 0 to 100.");
    let kind = fault(json!({ "battery": { "percent": "full" } }));
    assert_eq!(kind.message, "battery.percent must be a whole number.");
    assert_eq!(
      fault(json!({ "battery": { "level": 4 } })).path,
      "battery.level"
    );
    let choice = fault(json!({ "network": { "kind": "5g" } }));
    assert!(choice.message.contains("wifi, mobile"), "{choice:?}");
    let form = fault(json!({ "sim": { "imei": ["123"] } }));
    assert_eq!(form.path, "sim.imei[0]");
    let file = fault(json!({ "files": [{ "path": "/a", "text": "x", "file": "/b" }] }));
    assert_eq!(file.path, "files[0]");
    assert_eq!(fault(json!({ "contacts": [{}] })).path, "contacts[0].name");
    assert_eq!(
      fault(json!({ "place": { "route": {} } })).path,
      "place.route"
    );
  }

  #[test]
  fn only_a_change_can_have_null_and_never_in_a_list() {
    let change = object(json!({ "battery": null, "screen": { "width": null } }));
    assert_eq!(check_change(&change), Ok(()));
    assert!(check(&change).is_err());
    assert!(check_change(&object(json!({ "files": [null] }))).is_err());
  }

  #[test]
  fn a_change_goes_on_top_and_null_takes_it_away() {
    let mut changes = Object::new();
    apply(
      &mut changes,
      &object(json!({ "battery": { "percent": 5, "cycles": 9 }, "files": [] })),
    );
    apply(
      &mut changes,
      &object(json!({ "battery": { "percent": 6 } })),
    );
    assert_eq!(get(&changes, "battery.percent"), Some(&json!(6)));
    assert_eq!(get(&changes, "battery.cycles"), Some(&json!(9)));
    let back = json!({ "battery": { "percent": null, "cycles": null }, "files": null });
    apply(&mut changes, &object(back));
    assert!(changes.is_empty(), "{changes:?}");
  }

  #[test]
  fn paths_end_at_lists_and_maps() {
    let phone = object(json!({
      "battery": { "percent": 5 },
      "features": { "android.hardware.nfc": true },
      "build": { "properties": { "vendor": { "ro.a": "1" } } },
      "sensors": [],
    }));
    let mut all = paths(&phone);
    all.sort();
    let wanted = [
      "battery.percent",
      "build.properties.vendor",
      "features",
      "sensors",
    ];
    assert_eq!(all, wanted);
    assert!(is_listed(&["build", "sim"], "build.properties.vendor"));
    assert!(!is_listed(&["build.id"], "build.identity"));
  }

  #[test]
  fn a_patch_has_what_is_new_and_null_for_what_is_gone() {
    let before = object(json!({ "battery": { "percent": 5, "cycles": 1 }, "files": [] }));
    let after = object(json!({ "battery": { "percent": 6 }, "files": [] }));
    let news = differences(&before, &after);
    assert_eq!(news, ["battery.cycles", "battery.percent"]);
    let patch = Value::Object(patch(&after, &news));
    assert_eq!(
      patch,
      json!({ "battery": { "cycles": null, "percent": 6 } })
    );
  }

  #[test]
  fn what_changes_in_an_open_app_comes_from_the_schema() {
    assert!(is_listed(&LIVE, "battery.percent"));
    assert!(is_listed(&LIVE, "identity.name"));
    assert!(!is_listed(&LIVE, "identity.model"));
  }

  #[test]
  fn an_open_app_takes_new_values_of_a_sensor_and_no_other_sensor() {
    let phone = |name: &str, lux: f64| {
      let light = json!({ "type": "android.sensor.light", "name": name, "values": [lux] });
      object(json!({ "sensors": [light] }))
    };
    let (before, brighter) = (phone("A", 140.0), phone("A", 900.0));
    assert!(is_live(&before, &brighter, "sensors"));
    assert!(!is_live(&before, &phone("B", 140.0), "sensors"));
    assert!(!is_live(
      &before,
      &object(json!({ "sensors": [] })),
      "sensors"
    ));
    assert!(!is_live(&before, &Object::new(), "sensors"));
    // One value of a group can be live and another not.
    let clock = |at: i64| object(json!({ "clock": { "offset_ms": at, "started_at": at } }));
    assert!(is_live(&clock(0), &clock(5), "clock.offset_ms"));
    assert!(!is_live(&clock(0), &clock(5), "clock.started_at"));
  }
}
