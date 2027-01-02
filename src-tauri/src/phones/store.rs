//! Which phones there are: one JSON file, written atomically with one backup.
//!
//! A record keeps what was made for the phone and what a person changed, not
//! the facts of its model. So a corrected fact in the catalog reaches each
//! phone, and its identifiers stay as they are.

use super::catalog::{Model, Variant};
use super::countries::{self, Country, Operator, Zone};
use super::derive::{check_fit, derive};
use super::made::{self, Home};
use super::model::{Failure, FailureKind, Route};
use super::values::{self, Object, merge, set};
use crate::store::atomic_json;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};

pub const FILE_NAME: &str = "phones.json";
/// The longest name a person can give.
pub const MAX_NAME_CHARS: usize = 80;
const DAY_MS: i64 = 86_400_000;
/// People start a phone again about this often.
const LONGEST_UPTIME_MS: i64 = 16 * DAY_MS;
/// What belongs to one phone only, so a second one never gets it.
const IDENTIFIERS: [&str; 10] = [
  "identity.serial",
  "identity.android_id",
  "sim.imei",
  "sim.imsi",
  "sim.iccid",
  "sim.number",
  "network.addresses",
  "network.wifi.mac_address",
  "network.wifi.bssid",
  "bluetooth.address",
];

/// What a person sets for themselves, and not for one model.
const OF_THE_PERSON: [&str; 4] = ["region", "place", "network", "sim"];

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
struct Contents {
  phones: Vec<Record>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Record {
  pub id: String,
  /// The name a person gave. `None` shows that of the model.
  #[serde(default)]
  pub name: Option<String>,
  pub model: String,
  pub variant: Variant,
  pub created_at: i64,
  /// All random values come from it.
  pub seed: String,
  pub country: String,
  /// What was made for this phone.
  pub made: Object,
  /// What a person changed.
  #[serde(default)]
  pub changes: Object,
  #[serde(default)]
  pub route: Route,
  #[serde(default)]
  pub follows_route: bool,
}

/// What a person chooses for a new phone. `None` is a good default.
#[derive(Debug, Clone, Default)]
pub struct Wanted {
  pub model: String,
  pub name: Option<String>,
  pub variant: Option<Variant>,
  pub country: Option<String>,
}

/// Where the traffic of a route leaves.
#[derive(Debug, Clone, PartialEq)]
pub struct Exit {
  pub country: String,
  pub time_zone: Option<String>,
  pub latitude: Option<f64>,
  pub longitude: Option<f64>,
}

impl Record {
  /// The facts of its model. A model that a later version took out is no
  /// reason to lose the phone.
  pub fn facts(&self) -> &'static Model {
    Model::find(&self.model).unwrap_or_else(|| {
      log::warn!("the model {} is not in the catalog any more", self.model);
      Model::first()
    })
  }

  pub fn title(&self) -> String {
    match &self.name {
      Some(name) => name.clone(),
      None => self.facts().full_name(),
    }
  }

  /// Everything that apps read from it.
  pub fn device(&self) -> Object {
    let mut device = self.facts().device(self.variant);
    merge(&mut device, &self.made);
    merge(&mut device, &self.changes);
    derive(&mut device, &self.changes, &self.seed);
    device
  }

  fn new(wanted: Wanted) -> Result<Self, Failure> {
    let model = Model::find(&wanted.model).ok_or_else(|| {
      Failure::new(
        FailureKind::NotFound,
        format!("There is no model {:?}.", wanted.model),
      )
    })?;
    let variant = wanted.variant.unwrap_or(model.variants[0]);
    if !model.variants.contains(&variant) {
      return Err(Failure::new(
        FailureKind::NotFound,
        format!(
          "{} was not sold with {} GB of memory and {} GB of storage.",
          model.full_name(),
          variant.ram,
          variant.storage
        ),
      ));
    }
    let (country, zone) = match &wanted.country {
      Some(code) => {
        let country = known_country(code)?;
        (country, &country.zones[0])
      }
      None => countries::here(),
    };
    let (seed, now) = (new_seed()?, now());
    let home = Home {
      country,
      operator: any_operator(country, &seed),
      zone,
    };
    Ok(Self {
      id: uuid::Uuid::new_v4().simple().to_string(),
      name: clean_name(wanted.name.as_deref().unwrap_or_default()),
      model: model.id.clone(),
      variant,
      created_at: now,
      made: made::make(model, variant, home, &seed, now),
      seed,
      country: country.code.clone(),
      changes: Object::new(),
      route: Route::Computer,
      follows_route: true,
    })
  }

  /// Where it is now, for values that are made again.
  fn home(&self) -> Result<Home<'static>, Failure> {
    let country = known_country(&self.country)?;
    let text = |path: &str| values::get(&self.made, path).and_then(Value::as_str);
    let operator = text("sim.operator")
      .and_then(|code| country.operators.iter().find(|known| known.code == code))
      .unwrap_or_else(|| any_operator(country, &self.seed));
    let zone = text("region.time_zone").and_then(|name| country.zone(name));
    Ok(Home {
      country,
      operator,
      zone: zone.unwrap_or(&country.zones[0]),
    })
  }

  /// New identifiers, and nothing of the old ones left.
  fn renew(&mut self) -> Result<(), Failure> {
    let home = self.home()?;
    self.seed = new_seed()?;
    self.made = made::make(self.facts(), self.variant, home, &self.seed, now());
    self.forget_given_identifiers();
    Ok(())
  }

  /// Those that a person gave.
  fn forget_given_identifiers(&mut self) {
    let mut gone = Object::new();
    for path in IDENTIFIERS {
      set(&mut gone, path, Value::Null);
    }
    values::apply(&mut self.changes, &gone);
  }

  /// Be where another phone is, with its connection. The identifiers and what
  /// belongs to the model stay.
  fn live_as(&mut self, other: &Self) -> Result<(), Failure> {
    self.move_to(other.home()?, false);
    if let Some(place) = other.made.get("place") {
      self.made.insert("place".into(), place.clone());
    }
    for group in OF_THE_PERSON {
      if let Some(changed) = other.changes.get(group) {
        self.changes.insert(group.into(), changed.clone());
      }
    }
    self.forget_given_identifiers();
    self.route.clone_from(&other.route);
    self.follows_route = other.follows_route;
    Ok(())
  }

  /// Another country, or another operator of the same one.
  fn move_to(&mut self, home: Home<'_>, keeps_place: bool) {
    let mut regional = made::regional(self.facts(), home, &self.seed);
    let now = values::get(&self.device(), "place").cloned();
    if let Some(place) = now.filter(|_| keeps_place) {
      regional.insert("place".into(), place);
    }
    merge(&mut self.made, &regional);
    self.country.clone_from(&home.country.code);
    // What the person chose for the old country would not fit the new one.
    let mut gone = json!({ "sim": null, "network": { "mobile": null }, "region": {
      "locale": null, "time_zone": null, "is_24_hour": null,
    }});
    if !keeps_place {
      gone["place"] = json!({ "latitude": null, "longitude": null, "altitude": null });
    }
    if let Value::Object(gone) = gone {
      values::apply(&mut self.changes, &gone);
    }
  }

  /// Go to the place where the traffic leaves. What a person changed stays.
  fn follow(&mut self, exit: &Exit) -> Result<(), Failure> {
    let country = known_country(&exit.country)?;
    let zone = exit
      .time_zone
      .as_deref()
      .and_then(|name| country.zone(name));
    let operator = if self.country == country.code {
      self.home()?.operator
    } else {
      any_operator(country, &self.seed)
    };
    let home = Home {
      country,
      operator,
      zone: zone.unwrap_or(&country.zones[0]),
    };
    let mut regional = made::regional(self.facts(), home, &self.seed);
    if let (Some(latitude), Some(longitude)) = (exit.latitude, exit.longitude) {
      let altitude = Some(home.zone.altitude);
      let place = made::place(latitude, longitude, altitude, &self.seed);
      regional.insert("place".into(), place);
    }
    merge(&mut self.made, &regional);
    self.country.clone_from(&country.code);
    Ok(())
  }
}

fn known_country(code: &str) -> Result<&'static Country, Failure> {
  Country::find(&code.to_uppercase()).ok_or_else(|| {
    Failure::new(
      FailureKind::NotFound,
      format!("EmuFleet has no operators for the country {code:?}. Choose another one."),
    )
  })
}

fn any_operator<'a>(country: &'a Country, seed: &str) -> &'a Operator {
  super::rng::Rng::new(seed, &country.code).choose(&country.operators)
}

fn new_seed() -> Result<String, Failure> {
  let mut bytes = [0; 16];
  getrandom::fill(&mut bytes)
    .map_err(|error| Failure::other(format!("This computer gave no random numbers: {error}")))?;
  Ok(bytes.iter().map(|byte| format!("{byte:02x}")).collect())
}

fn now() -> i64 {
  chrono::Utc::now().timestamp_millis()
}

/// A name as it is kept. An empty one is none.
fn clean_name(name: &str) -> Option<String> {
  let name: String = name.trim().chars().take(MAX_NAME_CHARS).collect();
  (!name.is_empty()).then_some(name)
}

#[derive(Debug)]
pub struct Phones {
  path: PathBuf,
  contents: Mutex<Contents>,
  /// Held during a change, so changes come one after the other.
  writing: Mutex<()>,
  warning: Option<String>,
}

impl Phones {
  pub fn open(folder: &Path) -> Self {
    let path = folder.join(FILE_NAME);
    let (contents, warning) =
      atomic_json::load_json::<Contents>(&path, &atomic_json::now_stamp()).into_parts();
    let warning = warning.map(|text| format!("The list of phones {text}"));
    if let Some(warning) = &warning {
      log::error!("{warning}");
    }
    Self {
      path,
      contents: Mutex::new(contents.unwrap_or_default()),
      writing: Mutex::default(),
      warning,
    }
  }

  /// What was wrong with the file when it was read.
  pub fn warning(&self) -> Option<&str> {
    self.warning.as_deref()
  }

  fn lock(&self) -> MutexGuard<'_, Contents> {
    self.contents.lock().unwrap_or_else(PoisonError::into_inner)
  }

  /// Every phone, the oldest first.
  pub fn list(&self) -> Vec<Record> {
    self.lock().phones.clone()
  }

  pub fn find(&self, id: &str) -> Result<Record, Failure> {
    let contents = self.lock();
    let mut phones = contents.phones.iter();
    let found = phones.find(|phone| phone.id == id).cloned();
    found.ok_or_else(Failure::unknown_phone)
  }

  /// Change the list and write it. Nothing changes when the change or the
  /// write fails.
  fn update<R>(
    &self,
    change: impl FnOnce(&mut Vec<Record>) -> Result<R, Failure>,
  ) -> Result<R, Failure> {
    let _one_write = self.writing.lock().unwrap_or_else(PoisonError::into_inner);
    let mut next = self.lock().clone();
    let result = change(&mut next.phones)?;
    let json = serde_json::to_vec_pretty(&next)
      .map_err(|error| Failure::other(format!("Could not save the phones: {error}")))?;
    atomic_json::write_bytes(&self.path, &json)
      .map_err(|error| Failure::io("save the phones", &error))?;
    *self.lock() = next;
    Ok(result)
  }

  /// Change one phone. It is checked as a whole before it is written.
  fn edit(
    &self,
    id: &str,
    change: impl FnOnce(&mut Record) -> Result<(), Failure>,
  ) -> Result<Record, Failure> {
    self.update(|phones| {
      let phone = phones
        .iter_mut()
        .find(|phone| phone.id == id)
        .ok_or_else(Failure::unknown_phone)?;
      change(phone)?;
      let device = phone.device();
      values::check(&device)?;
      check_fit(&device)?;
      Ok(phone.clone())
    })
  }

  /// Have one phone at least. Answers the first one.
  pub fn first(&self) -> Result<Record, Failure> {
    if let Some(phone) = self.lock().phones.first() {
      return Ok(phone.clone());
    }
    self.create(Wanted {
      model: Model::first().id.clone(),
      ..Wanted::default()
    })
  }

  pub fn create(&self, wanted: Wanted) -> Result<Record, Failure> {
    let phone = Record::new(wanted)?;
    self.update(|phones| {
      phones.push(phone.clone());
      Ok(phone)
    })
  }

  /// A phone of another model with the country, the place, the network and the
  /// route of this one.
  pub fn create_beside(&self, id: &str, model: &Model) -> Result<Record, Failure> {
    let other = self.find(id)?;
    let mut phone = Record::new(Wanted {
      model: model.id.clone(),
      ..Wanted::default()
    })?;
    phone.live_as(&other)?;
    let device = phone.device();
    values::check(&device)?;
    check_fit(&device)?;
    self.update(|phones| {
      phones.push(phone.clone());
      Ok(phone)
    })
  }

  pub fn rename(&self, id: &str, name: &str) -> Result<Record, Failure> {
    self.edit(id, |phone| {
      phone.name = clean_name(name);
      Ok(())
    })
  }

  pub fn change(&self, id: &str, change: &Object) -> Result<Record, Failure> {
    values::check_change(change)?;
    self.edit(id, |phone| {
      values::apply(&mut phone.changes, change);
      Ok(())
    })
  }

  pub fn reset(&self, id: &str) -> Result<Record, Failure> {
    self.edit(id, |phone| {
      phone.changes.clear();
      Ok(())
    })
  }

  pub fn set_country(
    &self,
    id: &str,
    country: &str,
    operator: Option<&str>,
    keeps_place: bool,
  ) -> Result<Record, Failure> {
    let country = known_country(country)?;
    self.edit(id, |phone| {
      let operator = match operator {
        None => any_operator(country, &phone.seed),
        Some(code) => country
          .operators
          .iter()
          .find(|known| known.code == code)
          .ok_or_else(|| {
            Failure::new(
              FailureKind::NotFound,
              format!("{} has no operator with the code {code}.", country.code),
            )
          })?,
      };
      let zone: &Zone = &country.zones[0];
      let home = Home {
        country,
        operator,
        zone,
      };
      phone.move_to(home, keeps_place);
      Ok(())
    })
  }

  pub fn renew(&self, id: &str) -> Result<Record, Failure> {
    self.edit(id, Record::renew)
  }

  /// A second phone with the changes of the first. Identifiers that a person
  /// gave the first one stay with it.
  pub fn duplicate(&self, id: &str) -> Result<Record, Failure> {
    let mut copy = self.find(id)?;
    copy.renew()?;
    copy.id = uuid::Uuid::new_v4().simple().to_string();
    copy.created_at = now();
    self.update(|phones| {
      let taken: Vec<String> = phones.iter().map(Record::title).collect();
      let base = copy.title();
      copy.name = (2..)
        .map(|number| format!("{base} {number}"))
        .find(|name| !taken.contains(name));
      phones.push(copy.clone());
      Ok(copy)
    })
  }

  pub fn remove(&self, id: &str) -> Result<(), Failure> {
    self.update(|phones| {
      phones.retain(|phone| phone.id != id);
      Ok(())
    })
  }

  pub fn set_route(&self, id: &str, route: Route, follows: bool) -> Result<Record, Failure> {
    self.edit(id, |phone| {
      phone.route = route;
      phone.follows_route = follows;
      Ok(())
    })
  }

  pub fn follow(&self, id: &str, exit: &Exit) -> Result<Record, Failure> {
    self.edit(id, |phone| phone.follow(exit))
  }

  /// No app of the phone is open. A phone that ran for long was started again
  /// meanwhile.
  pub fn restart_if_old(&self, id: &str) -> Result<(), Failure> {
    let phone = self.find(id)?;
    let started = values::get(&phone.device(), "clock.started_at").and_then(Value::as_i64);
    let is_changed = values::has(&phone.changes, "clock.started_at");
    if is_changed || started.is_some_and(|at| now() - at < LONGEST_UPTIME_MS) {
      return Ok(());
    }
    let mut rng = super::rng::Rng::new(&phone.seed, &format!("start {}", now() / DAY_MS));
    let at = now() - rng.between(DAY_MS / 24, 4 * DAY_MS);
    let set_start = |phone: &mut Record| {
      set(&mut phone.made, "clock.started_at", json!(at));
      Ok(())
    };
    self.edit(id, set_start).map(drop)
  }

  /// The phone has moved a step. It counts at once, and [`Phones::flush`]
  /// writes it: a walk of an hour is no reason to write 3600 times.
  pub fn note_place(&self, id: &str, place: &Value) {
    let mut contents = self.lock();
    if let Some(phone) = contents.phones.iter_mut().find(|phone| phone.id == id) {
      phone.changes.insert("place".into(), place.clone());
    }
  }

  /// Write what [`Phones::note_place`] has changed.
  pub fn flush(&self) -> Result<(), Failure> {
    self.update(|_| Ok(()))
  }

  /// The phones that use a route, by name.
  pub fn users_of(&self, route_id: &str) -> Vec<String> {
    let uses = |phone: &&Record| matches!(&phone.route, Route::Route { route_id: known } if known == route_id);
    self
      .lock()
      .phones
      .iter()
      .filter(uses)
      .map(Record::title)
      .collect()
  }
}
