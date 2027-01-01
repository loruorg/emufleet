//! Agent tools for the phones that the apps run on. Each one calls what the
//! Phones screens call.

use super::app::to_json;
use super::backend::{ApiError, Outcome};
use super::tools::{
  Effect, NoArgs, ParseError, Tool, args, invalid, object, require_absolute, require_text,
};
use crate::compat::engine;
use crate::phones::catalog::{Model, Variant};
use crate::phones::countries::Country;
use crate::phones::model::{MovementAction, Phone, Route, Track};
use crate::phones::store::Wanted;
use crate::phones::values::Object;
use serde::{Deserialize, Deserializer};
use serde_json::{Value, json};

pub const NAMES: &[&str] = &[
  "list_phones",
  "get_phone",
  "list_phone_models",
  "list_phone_countries",
  "create_phone",
  "update_phone",
  "reset_phone",
  "renew_phone_identifiers",
  "move_phone",
  "duplicate_phone",
  "remove_phone",
];

/// A person walks at this speed, in meters per second.
const WALKING: f64 = 1.4;

#[derive(Debug, Clone, PartialEq)]
pub enum PhoneOp {
  List,
  Get(GetArgs),
  Models(ModelsArgs),
  Countries(CountriesArgs),
  Create(CreateArgs),
  Update(Box<UpdateArgs>),
  Reset(PhoneArgs),
  Renew(PhoneArgs),
  Move(MoveArgs),
  Duplicate(DuplicateArgs),
  Remove(PhoneArgs),
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PhoneArgs {
  pub phone_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GetArgs {
  pub phone_id: String,
  #[serde(default)]
  pub groups: Option<Vec<String>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ModelsArgs {
  #[serde(default)]
  pub maker: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CountriesArgs {
  #[serde(default)]
  pub country: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CreateArgs {
  pub model_id: String,
  #[serde(default)]
  pub name: Option<String>,
  #[serde(default)]
  pub variant: Option<Variant>,
  #[serde(default)]
  pub country: Option<String>,
}

/// A field that is not there leaves its value.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UpdateArgs {
  pub phone_id: String,
  #[serde(default)]
  pub name: Option<String>,
  #[serde(default)]
  pub country: Option<String>,
  #[serde(default)]
  pub operator: Option<String>,
  #[serde(default)]
  pub keep_place: bool,
  #[serde(default, deserialize_with = "present")]
  pub route_id: Option<Option<String>>,
  #[serde(default)]
  pub follows_route: Option<bool>,
  #[serde(default)]
  pub device: Option<Object>,
}

/// Tells `null` from a field that is not there.
fn present<'de, D: Deserializer<'de>>(value: D) -> Result<Option<Option<String>>, D::Error> {
  Option::deserialize(value).map(Some)
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MoveArgs {
  pub phone_id: String,
  #[serde(default)]
  pub file: Option<String>,
  #[serde(default)]
  pub points: Option<Vec<[f64; 2]>>,
  #[serde(default)]
  pub meters_per_second: Option<f64>,
  #[serde(default)]
  pub speed: Option<f64>,
  #[serde(default)]
  pub repeat: bool,
  #[serde(default)]
  pub action: Option<MovementAction>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DuplicateArgs {
  pub phone_id: String,
  #[serde(default)]
  pub with_apps: bool,
}

pub fn parse(name: &str, value: Value) -> Result<PhoneOp, ParseError> {
  Ok(match name {
    "list_phones" => {
      args::<NoArgs>(name, value)?;
      PhoneOp::List
    }
    "get_phone" => PhoneOp::Get(args(name, value)?),
    "list_phone_models" => PhoneOp::Models(args(name, value)?),
    "list_phone_countries" => PhoneOp::Countries(args(name, value)?),
    "create_phone" => {
      let a: CreateArgs = args(name, value)?;
      require_text("model_id", &a.model_id)?;
      PhoneOp::Create(a)
    }
    "update_phone" => {
      let a: UpdateArgs = args(name, value)?;
      if a.operator.is_some() && a.country.is_none() {
        return Err(invalid("An operator needs the country next to it."));
      }
      PhoneOp::Update(Box::new(a))
    }
    "reset_phone" => PhoneOp::Reset(args(name, value)?),
    "renew_phone_identifiers" => PhoneOp::Renew(args(name, value)?),
    "move_phone" => {
      let a: MoveArgs = args(name, value)?;
      let ways = [a.file.is_some(), a.points.is_some(), a.action.is_some()];
      if ways.into_iter().filter(|way| *way).count() != 1 {
        return Err(invalid("Give one of these: file, points or action."));
      }
      if let Some(file) = &a.file {
        require_absolute("file", file)?;
      }
      PhoneOp::Move(a)
    }
    "duplicate_phone" => PhoneOp::Duplicate(args(name, value)?),
    "remove_phone" => PhoneOp::Remove(args(name, value)?),
    other => return Err(ParseError::UnknownTool(other.to_string())),
  })
}

fn phone_id() -> Value {
  json!({
    "type": "string",
    "description": "Phone id from list_phones, or the exact name of the phone when only one has it.",
  })
}

fn phone_only() -> Value {
  object(json!({ "phone_id": phone_id() }), &["phone_id"])
}

pub fn tools() -> Vec<Tool> {
  vec![
    Tool {
      name: "list_phones",
      title: "List phones",
      description: "List the phones: id, name, model, country, route, the apps on each one and how it moves. A phone is a profile that apps run on. Every value that an app can read from a device comes from it. get_phone has the values. There is always at least one phone.",
      effect: Effect::ReadOnly,
      idempotent: true,
      input_schema: object(json!({}), &[]),
    },
    Tool {
      name: "get_phone",
      title: "Get phone",
      description: "Read what apps read from a phone, by group: identity, build, processor, memory, graphics, screen, battery, place, network, sim, sensors, cameras, codecs, audio, bluetooth, features, apps, settings, region, clock, web, files, contacts, messages, calls, calendar. changed lists the values that were changed by hand, live those that reach an open app at once, waiting those that an open app gets at its next start, and unseen those that apps cannot see yet.",
      effect: Effect::ReadOnly,
      idempotent: true,
      input_schema: object(
        json!({
          "phone_id": phone_id(),
          "groups": { "type": "array", "items": { "type": "string" }, "description": "Only these groups. All of them are about 40 KB." },
        }),
        &["phone_id"],
      ),
    },
    Tool {
      name: "list_phone_models",
      title: "List phone models",
      description: "List the models that a phone can be, such as Google Pixel 8: id, maker, name, year, kind, variants in GB and the build of Android 14.",
      effect: Effect::ReadOnly,
      idempotent: true,
      input_schema: object(
        json!({ "maker": { "type": "string", "description": "Only this maker, such as Samsung." } }),
        &[],
      ),
    },
    Tool {
      name: "list_phone_countries",
      title: "List countries for phones",
      description: "List the countries that a phone can be in. With country, also its languages, time zones and mobile operators with their codes.",
      effect: Effect::ReadOnly,
      idempotent: true,
      input_schema: object(
        json!({ "country": { "type": "string", "description": "Two letters, such as DE." } }),
        &[],
      ),
    },
    Tool {
      name: "create_phone",
      title: "Create phone",
      description: "Make a phone of a model. All its identifiers are made at that moment, fit together and stay the same. Only model_id is necessary.",
      effect: Effect::Write,
      idempotent: false,
      input_schema: object(
        json!({
          "model_id": { "type": "string", "description": "Model id from list_phone_models." },
          "name": { "type": "string" },
          "variant": object(
            json!({ "ram": { "type": "integer" }, "storage": { "type": "integer" } }),
            &["ram", "storage"],
          ),
          "country": { "type": "string", "description": "Two letters. Without it: the country of this computer." },
        }),
        &["model_id"],
      ),
    },
    Tool {
      name: "update_phone",
      title: "Change phone",
      description: "Change a phone. Only the given fields change. device takes values by group, such as {\"battery\": {\"percent\": 20}, \"place\": {\"latitude\": 52.5, \"longitude\": 13.4}}. Objects are merged, lists are replaced, and null brings the own value of the phone back. Place, battery, network, language, files and other values of live change open apps at once. The others wait for the next start of an app. {\"network\": {\"kind\": \"none\"}} takes the phone offline. The answer has the changed groups.",
      effect: Effect::Write,
      idempotent: true,
      input_schema: object(
        json!({
          "phone_id": phone_id(),
          "name": { "type": "string", "description": "An empty one brings the name of the model back." },
          "country": { "type": "string", "description": "Two letters. It brings a SIM, a language, a time zone, a place and networks from there." },
          "operator": { "type": "string", "description": "Code of an operator of that country, such as 26201." },
          "keep_place": { "type": "boolean", "description": "The phone stays where it is when its country changes." },
          "route_id": { "type": ["string", "null"], "description": "Send the traffic of its apps through this route from list_routes. null sends it direct." },
          "follows_route": { "type": "boolean", "description": "Take country, language, time zone and place from the address where the route leaves. It asks for them now." },
          "device": { "type": "object", "description": "Values with the names of get_phone." },
        }),
        &["phone_id"],
      ),
    },
    Tool {
      name: "reset_phone",
      title: "Reset values of phone",
      description: "Bring every own value of a phone back. Its identifiers, its apps and their data stay.",
      effect: Effect::Destructive,
      idempotent: true,
      input_schema: phone_only(),
    },
    Tool {
      name: "renew_phone_identifiers",
      title: "New identifiers for phone",
      description: "Give a phone a new serial number, Android ID, IMEI, SIM and addresses. Apps see another phone after that, and most of them sign the user out. Ask the user first.",
      effect: Effect::Destructive,
      idempotent: false,
      input_schema: phone_only(),
    },
    Tool {
      name: "move_phone",
      title: "Move phone",
      description: "Let the place of a phone follow a track: a GPX, KML or KMZ file, or a straight way through points. Open apps see place, speed and heading change about once a second. action controls a phone that moves: pause, play and stop. Give one of file, points and action.",
      effect: Effect::Write,
      idempotent: false,
      input_schema: object(
        json!({
          "phone_id": phone_id(),
          "file": { "type": "string", "description": "Absolute path of a track on this computer." },
          "points": { "type": "array", "minItems": 2, "items": { "type": "array", "items": { "type": "number" }, "minItems": 2, "maxItems": 2 }, "description": "Latitude and longitude of each point." },
          "meters_per_second": { "type": "number", "description": "For points. Default 1.4, a person who walks." },
          "speed": { "type": "number", "minimum": 0.1, "maximum": 10, "description": "1 is the time of the track." },
          "repeat": { "type": "boolean" },
          "action": { "type": "string", "enum": ["play", "pause", "stop"] },
        }),
        &["phone_id"],
      ),
    },
    Tool {
      name: "duplicate_phone",
      title: "Duplicate phone",
      description: "Make a second phone of the same model with the same changes and identifiers of its own. with_apps puts its apps there too, without their data, for a second account.",
      effect: Effect::Write,
      idempotent: false,
      input_schema: object(
        json!({ "phone_id": phone_id(), "with_apps": { "type": "boolean" } }),
        &["phone_id"],
      ),
    },
    Tool {
      name: "remove_phone",
      title: "Remove phone",
      description: "Remove a phone with its apps and all their data. This cannot be undone. When it was the last one, a new phone takes its place.",
      effect: Effect::Destructive,
      idempotent: true,
      input_schema: phone_only(),
    },
  ]
}

/// Find a phone by id, then by name in any case.
pub(super) fn find<'a>(phones: &'a [Phone], key: &str) -> Result<&'a Phone, ApiError> {
  if let Some(phone) = phones.iter().find(|phone| phone.id == key) {
    return Ok(phone);
  }
  let named: Vec<&Phone> = phones
    .iter()
    .filter(|phone| phone.name.eq_ignore_ascii_case(key))
    .collect();
  match named.as_slice() {
    [one] => Ok(one),
    [] => Err(ApiError::not_found(format!(
      "No phone has the id or name {key:?}. Call list_phones."
    ))),
    more => Err(ApiError::invalid(format!(
      "{} phones have the name {key:?}. Use the phone id from list_phones.",
      more.len()
    ))),
  }
}

pub(super) async fn phone(key: &str) -> Result<Phone, ApiError> {
  let phones = engine().all_phones().await;
  let phones = phones.map_err(ApiError::from_command)?;
  find(&phones, key).cloned()
}

/// A phone without its values.
fn short(phone: &Phone) -> Value {
  json!({
    "id": phone.id,
    "name": phone.name,
    "model_id": phone.model_id,
    "country": phone.country,
    "route": phone.route,
    "follows_route": phone.follows_route,
    "movement": phone.movement,
    "changed": phone.changed,
    "waiting": phone.waiting,
  })
}

/// A phone with some groups of its values, or with all.
fn with_groups(phone: Phone, groups: Option<&[String]>) -> Result<Value, ApiError> {
  let mut value = short(&phone);
  let mut device = phone.device;
  if let Some(groups) = groups {
    if let Some(unknown) = groups.iter().find(|group| !device.contains_key(*group)) {
      return Err(ApiError::invalid(format!(
        "A phone has no group {unknown:?}."
      )));
    }
    device.retain(|group, _| groups.contains(group));
  }
  value["live"] = json!(phone.live);
  value["unseen"] = json!(phone.unseen);
  value["device"] = Value::Object(device);
  Ok(value)
}

pub async fn run(op: PhoneOp) -> Result<Outcome, ApiError> {
  let engine = engine();
  match op {
    PhoneOp::List => {
      let phones = engine.all_phones().await.map_err(ApiError::from_command)?;
      let apps = engine.apps().await.map_err(ApiError::from_command)?;
      let all = phones.iter().map(|phone| {
        let mut value = short(phone);
        let own = apps.iter().filter(|app| app.phone_id == phone.id);
        value["apps"] = own
          .map(|app| json!({ "id": app.id, "name": app.name, "package": app.package, "state": app.state }))
          .collect();
        value
      });
      to_json(json!({ "phones": all.collect::<Vec<_>>() }))
    }
    PhoneOp::Get(a) => to_json(with_groups(phone(&a.phone_id).await?, a.groups.as_deref())?),
    PhoneOp::Models(a) => {
      let is_wanted = |maker: &str| {
        let wanted = a.maker.as_ref();
        wanted.is_none_or(|wanted| wanted.eq_ignore_ascii_case(maker))
      };
      let all: Vec<Value> = Model::cards()
        .into_iter()
        .filter(|card| is_wanted(card.maker))
        .map(|card| {
          json!({
            "id": card.id,
            "maker": card.maker,
            "name": card.name,
            "year": card.year,
            "kind": card.kind,
            "processor": card.processor,
            "variants": card.variants,
            "build": card.build,
          })
        })
        .collect();
      to_json(json!({ "models": all }))
    }
    PhoneOp::Countries(a) => {
      let mut all = Country::choices();
      let Some(code) = a.country else {
        let codes: Vec<String> = all.into_iter().map(|country| country.code).collect();
        return to_json(json!({ "countries": codes }));
      };
      all.retain(|country| country.code.eq_ignore_ascii_case(&code));
      match all.pop() {
        Some(country) => to_json(country),
        None => Err(ApiError::not_found(format!(
          "A phone cannot be in {code:?}. Call list_phone_countries."
        ))),
      }
    }
    PhoneOp::Create(a) => {
      let wanted = Wanted {
        model: a.model_id,
        name: a.name,
        variant: a.variant,
        country: a.country,
      };
      let made = engine.create_phone(wanted).await;
      to_json(short(&made.map_err(ApiError::from_command)?))
    }
    PhoneOp::Update(a) => update(*a).await,
    PhoneOp::Reset(a) => {
      let id = phone(&a.phone_id).await?.id;
      let reset = engine.reset_phone(&id).await;
      to_json(short(&reset.map_err(ApiError::from_command)?))
    }
    PhoneOp::Renew(a) => {
      let id = phone(&a.phone_id).await?.id;
      let renewed = engine.renew_phone(&id).await;
      to_json(short(&renewed.map_err(ApiError::from_command)?))
    }
    PhoneOp::Move(a) => {
      let id = phone(&a.phone_id).await?.id;
      let moved = match (a.action, a.file, a.points) {
        (Some(action), _, _) => engine.control_movement(&id, action, a.speed).await,
        (None, Some(file), _) => {
          let track = Track::File { file };
          engine
            .move_phone(&id, track, a.speed.unwrap_or(1.0), a.repeat)
            .await
        }
        (None, None, points) => {
          let track = Track::Points {
            points: points.unwrap_or_default(),
            meters_per_second: a.meters_per_second.unwrap_or(WALKING),
          };
          engine
            .move_phone(&id, track, a.speed.unwrap_or(1.0), a.repeat)
            .await
        }
      };
      to_json(short(&moved.map_err(ApiError::from_command)?))
    }
    PhoneOp::Duplicate(a) => {
      let id = phone(&a.phone_id).await?.id;
      let copy = engine.duplicate_phone(&id, a.with_apps).await;
      to_json(short(&copy.map_err(ApiError::from_command)?))
    }
    PhoneOp::Remove(a) => {
      let id = phone(&a.phone_id).await?.id;
      let removed = engine.remove_phone(&id).await;
      removed.map_err(ApiError::from_command)?;
      to_json(json!({ "phone_id": id, "removed": true }))
    }
  }
}

async fn update(a: UpdateArgs) -> Result<Outcome, ApiError> {
  let engine = engine();
  let mut now = phone(&a.phone_id).await?;
  let id = now.id.clone();
  if let Some(name) = &a.name {
    now = engine
      .rename_phone(&id, name)
      .await
      .map_err(ApiError::from_command)?;
  }
  if a.route_id.is_some() || a.follows_route.is_some() {
    let route = match a.route_id {
      None => now.route,
      Some(None) => Route::Computer,
      Some(Some(route_id)) => Route::Route { route_id },
    };
    let follows = a.follows_route.unwrap_or(now.follows_route);
    now = engine
      .set_phone_route(&id, route, follows)
      .await
      .map_err(ApiError::from_command)?;
  }
  if let Some(country) = &a.country {
    now = engine
      .set_phone_country(&id, country, a.operator, a.keep_place)
      .await
      .map_err(ApiError::from_command)?;
  }
  let groups: Vec<String> = a.device.iter().flat_map(Object::keys).cloned().collect();
  if let Some(device) = a.device {
    now = engine
      .change_phone(&id, device)
      .await
      .map_err(ApiError::from_command)?;
  }
  to_json(with_groups(now, Some(&groups))?)
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn every_name_has_a_tool() {
    let names: Vec<&str> = tools().iter().map(|tool| tool.name).collect();
    assert_eq!(names, NAMES);
  }

  #[test]
  fn a_move_has_one_way_and_an_operator_has_its_country() {
    let moves = |value: Value| parse("move_phone", value);
    assert!(moves(json!({ "phone_id": "a" })).is_err());
    assert!(moves(json!({ "phone_id": "a", "action": "pause", "points": [] })).is_err());
    assert!(moves(json!({ "phone_id": "a", "file": "way.gpx" })).is_err());
    assert!(moves(json!({ "phone_id": "a", "points": [[1, 2], [3, 4]] })).is_ok());
    let update = |value: Value| parse("update_phone", value);
    assert!(update(json!({ "phone_id": "a", "operator": "26201" })).is_err());
    let Ok(PhoneOp::Update(direct)) = update(json!({ "phone_id": "a", "route_id": null })) else {
      panic!("an update");
    };
    assert_eq!(direct.route_id, Some(None));
  }
}
