//! The phones that the apps run on: every change of a phone, and how it
//! reaches the open apps.
//!
//! [`crate::phones`] knows what a phone is. This part knows which apps are
//! open on it. An open app gets what differs between the phone that it has and
//! the phone as it is now ([`Engine::bring`]), so two changes at the same time
//! end well, and so does one that came while the app started.

use super::abi;
use super::calls;
use super::driver::Driver;
use super::engine::{Engine, blocking};
use super::host::Change;
use super::library::{Entry, Library, OldNetwork};
use super::live::RunsWith;
use super::model::{App, AppState, Failure, FailureKind};
use super::program;
use super::route;
use crate::phones::catalog::Model;
use crate::phones::model::{self as shapes, Phone, Route};
use crate::phones::store::{Phones, Record, Wanted};
use crate::phones::values::{self, Object};
use serde_json::{Value, json};
use std::sync::Arc;

type Answer<T> = Result<T, shapes::Failure>;

/// True when a phone with these values runs an app with machine code for
/// `abis`.
fn runs_on(abis: &[String], device: &Object) -> bool {
  let types = values::get(device, "processor.abis").and_then(Value::as_array);
  let types = types.into_iter().flatten().filter_map(Value::as_str);
  abi::runs_on(abis, &types.collect::<Vec<_>>())
}

/// Put the apps of a list without phones on phones, and have one phone at
/// least.
pub(super) fn settle(library: &Library, phones: &Phones) {
  let known: Vec<String> = phones.list().into_iter().map(|phone| phone.id).collect();
  let moved = library.move_in(&known, |network| {
    let made = make_for(phones, network);
    made.map_err(|failure| Failure::other(failure.message))
  });
  if let Err(failure) = moved {
    log::error!("the apps did not get a phone: {failure}");
  }
  if let Err(failure) = phones.first() {
    log::error!("there is no phone: {failure}");
  }
}

/// A phone that goes to the internet as an app did. Nobody has looked at the
/// processors of these apps yet, so it is one that runs all of them.
fn make_for(phones: &Phones, network: &OldNetwork) -> Answer<String> {
  let phone = phones.create(Wanted {
    model: Model::for_old_apps().id.clone(),
    ..Wanted::default()
  })?;
  match network {
    OldNetwork::Computer => {}
    OldNetwork::Off => {
      let offline = json!({ "network": { "kind": "none" } });
      phones.change(&phone.id, offline.as_object().unwrap_or(&Object::new()))?;
    }
    OldNetwork::Route { route_id } => {
      let route = Route::Route {
        route_id: route_id.clone(),
      };
      phones.set_route(&phone.id, route, false)?;
    }
  }
  Ok(phone.id)
}

/// True when a phone lets its apps go to the internet.
pub(super) fn is_online(device: &Object) -> bool {
  values::get(device, "network.kind").and_then(Value::as_str) != Some("none")
}

impl Engine {
  // -------------------------------------------------------------------------
  // What the interface sees
  // -------------------------------------------------------------------------

  fn view_phone(&self, phone: &Record) -> Phone {
    let device = phone.device();
    let unseen = self.unseen();
    let mut waiting: Vec<String> = self
      .library
      .all_on(&phone.id)
      .iter()
      .filter_map(|found| self.live.runs_with(&found.entry.id))
      .flat_map(|with| waits(&with, &device, &unseen))
      .collect();
    waiting.sort();
    waiting.dedup();
    Phone {
      id: phone.id.clone(),
      name: phone.title(),
      model_id: phone.model.clone(),
      created_at: phone.created_at,
      country: phone.country.clone(),
      route: phone.route.clone(),
      follows_route: phone.follows_route,
      movement: self.walks.movement(&phone.id),
      changed: values::paths(&phone.changes),
      live: values::LIVE.clone(),
      waiting,
      unseen,
      device,
    }
  }

  /// What the program that runs the apps does not show to them yet.
  fn unseen(&self) -> Vec<String> {
    calls::unseen(&self.program_version())
  }

  /// The version that runs the apps, or the one that setup gets.
  fn program_version(&self) -> String {
    let here = self.programs.find().map(|program| program.version);
    here.unwrap_or_else(|| program::pins().version.clone())
  }

  /// A phone as the program takes it. `None` for a program of before that.
  pub(super) fn hand_over(&self, device: &Object) -> Option<Object> {
    calls::takes_phones(&self.program_version()).then(|| calls::device(device))
  }

  /// Something of the phone that an open app has not got.
  pub(super) fn is_behind(&self, app: &Entry, with: &RunsWith) -> bool {
    let Ok(phone) = self.phones.find(&app.phone) else {
      return false;
    };
    with.route != phone.route || !waits(with, &phone.device(), &self.unseen()).is_empty()
  }

  pub fn phone(&self, id: &str) -> Answer<Phone> {
    Ok(self.view_phone(&self.phones.find(id)?))
  }

  /// Every phone, the oldest first.
  pub async fn all_phones(self: &Arc<Self>) -> Answer<Vec<Phone>> {
    let phones = self.phones.list();
    if phones.is_empty() {
      let first = self.write_phones(|phones| phones.first()).await?;
      return Ok(vec![self.view_phone(&first)]);
    }
    Ok(phones.iter().map(|phone| self.view_phone(phone)).collect())
  }

  pub(super) fn tell_phone(&self, id: &str) {
    if let (Some(host), Ok(phone)) = (self.host(), self.phone(id)) {
      host.tell(Change::Phone(Box::new(phone)));
    }
  }

  // -------------------------------------------------------------------------
  // Changes
  // -------------------------------------------------------------------------

  /// Change the phones and wait for the disk, away from the async threads.
  async fn write_phones<R: Send + 'static>(
    &self,
    change: impl FnOnce(&Phones) -> Answer<R> + Send + 'static,
  ) -> Answer<R> {
    let phones = self.phones.clone();
    blocking(move || change(&phones)).await?
  }

  /// Change one phone, bring the change to its open apps, and tell the
  /// windows.
  async fn write_phone(
    self: &Arc<Self>,
    change: impl FnOnce(&Phones) -> Answer<Record> + Send + 'static,
  ) -> Answer<Phone> {
    let phone = self.write_phones(change).await?;
    self.bring_all(&phone.id).await;
    for found in self.library.all_on(&phone.id) {
      if self.live.state(&found.entry.id) != AppState::Stopped {
        self.tell(&found.entry.id);
      }
    }
    self.tell_phone(&phone.id);
    self.phone(&phone.id)
  }

  pub async fn create_phone(self: &Arc<Self>, wanted: Wanted) -> Answer<Phone> {
    self.write_phone(move |phones| phones.create(wanted)).await
  }

  pub async fn rename_phone(self: &Arc<Self>, id: &str, name: &str) -> Answer<Phone> {
    let (id, name) = (id.to_string(), name.to_string());
    self
      .write_phone(move |phones| phones.rename(&id, &name))
      .await
  }

  pub async fn change_phone(self: &Arc<Self>, id: &str, change: Object) -> Answer<Phone> {
    let id = id.to_string();
    if change.contains_key("place") {
      self.walks.stop(&id);
    }
    self
      .write_phone(move |phones| phones.change(&id, &change))
      .await
  }

  pub async fn reset_phone(self: &Arc<Self>, id: &str) -> Answer<Phone> {
    let id = id.to_string();
    self.walks.stop(&id);
    self.write_phone(move |phones| phones.reset(&id)).await
  }

  pub async fn set_phone_country(
    self: &Arc<Self>,
    id: &str,
    country: &str,
    operator: Option<String>,
    keeps_place: bool,
  ) -> Answer<Phone> {
    let (id, country) = (id.to_string(), country.to_string());
    if !keeps_place {
      self.walks.stop(&id);
    }
    self
      .write_phone(move |phones| {
        phones.set_country(&id, &country, operator.as_deref(), keeps_place)
      })
      .await
  }

  pub async fn renew_phone(self: &Arc<Self>, id: &str) -> Answer<Phone> {
    let id = id.to_string();
    self.write_phone(move |phones| phones.renew(&id)).await
  }

  /// A second phone of the same model, and on wish with the same apps.
  pub async fn duplicate_phone(self: &Arc<Self>, id: &str, with_apps: bool) -> Answer<Phone> {
    let origin = id.to_string();
    let copy = self
      .write_phone(move |phones| phones.duplicate(&origin))
      .await?;
    if with_apps {
      for found in self.library.all_on(id) {
        self.put_on(&found.entry.id, &copy.id).await?;
      }
    }
    Ok(copy)
  }

  /// Remove a phone with its apps and their data. The last one gets a
  /// successor.
  pub async fn remove_phone(self: &Arc<Self>, id: &str) -> Answer<()> {
    self.phones.find(id)?;
    self.walks.stop(id);
    for found in self.library.all_on(id) {
      self.remove(&found.entry.id).await.map_err(|failure| {
        let name = found.name();
        let message = format!("{name} could not be removed: {failure}");
        shapes::Failure::new(shapes::FailureKind::InUse, message)
      })?;
    }
    let gone = id.to_string();
    let first = self
      .write_phones(move |phones| {
        phones.remove(&gone)?;
        phones.first()
      })
      .await?;
    if let Some(host) = self.host() {
      host.tell(Change::PhoneRemoved(id.to_string()));
    }
    self.tell_phone(&first.id);
    Ok(())
  }

  pub async fn set_phone_route(
    self: &Arc<Self>,
    id: &str,
    route: Route,
    follows: bool,
  ) -> Answer<Phone> {
    route::check(&route)?;
    let phone = id.to_string();
    let set = self
      .write_phone(move |phones| phones.set_route(&phone, route, follows))
      .await?;
    if follows && set.route != Route::Computer {
      // The route counts from now on, also when it does not answer yet.
      return self.follow_route(id).await;
    }
    Ok(set)
  }

  /// Take country, language, time zone and place from where the traffic
  /// leaves.
  pub async fn follow_route(self: &Arc<Self>, id: &str) -> Answer<Phone> {
    let phone = self.phones.find(id)?;
    let exit = route::exit(&phone.route).await?;
    let id = id.to_string();
    self
      .write_phone(move |phones| phones.follow(&id, &exit))
      .await
  }

  // -------------------------------------------------------------------------
  // Open apps
  // -------------------------------------------------------------------------

  /// Before an app starts on a phone where no other one is open.
  pub(super) async fn refresh_phone(&self, id: &str) {
    let open = self.library.all_on(id);
    let open = open
      .iter()
      .filter(|found| self.live.state(&found.entry.id) != AppState::Stopped);
    if open.count() > 1 {
      return;
    }
    let phone = id.to_string();
    let refreshed = self
      .write_phones(move |phones| phones.restart_if_old(&phone))
      .await;
    if let Err(failure) = refreshed {
      log::warn!("a phone runs for longer than phones do: {failure}");
    }
  }

  /// Bring every open app of a phone to what the phone is now.
  pub(super) async fn bring_all(&self, phone: &str) {
    for found in self.library.all_on(phone) {
      let id = &found.entry.id;
      if self.live.state(id) != AppState::Stopped {
        self.bring(id).await;
      }
    }
  }

  /// Bring an open app to what its phone is now. What does not change in an
  /// open app waits for the next start.
  pub(super) async fn bring(&self, id: &str) {
    let _one_change = self.bringing.lock().await;
    let (Some((attempt, session)), Some(driver)) =
      (self.live.any_session(id), self.running_driver())
    else {
      return;
    };
    let known = self.live.runs_with(id).zip(self.library.find(id).ok());
    let Some((with, found)) = known else {
      return;
    };
    let Ok(phone) = self.phones.find(&found.entry.phone) else {
      return;
    };
    let device = phone.device();
    let is_online = is_online(&device);
    if with.route != phone.route || self::is_online(&with.device) != is_online {
      let gateway = route::gateway(id, attempt);
      match change_network(&gateway, &driver, &session, &phone.route, is_online).await {
        Ok(()) => self.live.applied(id, |now| now.route = phone.route.clone()),
        Err(failure) => log::warn!("the route waits for the next start: {failure}"),
      }
    }
    let news = waits(&with, &device, &self.unseen());
    let (live, late): (Vec<String>, Vec<String>) = news
      .into_iter()
      .partition(|path| values::is_live(&with.device, &device, path));
    if !late.is_empty() {
      log::info!("waits for the next start of the app: {}", late.join(", "));
    }
    if live.is_empty() {
      return;
    }
    let patch = values::patch(&device, &live);
    match calls::set_device(&driver, &session, &patch).await {
      Ok(()) => self.live.applied(id, |now| {
        for path in &live {
          values::copy(&device, &mut now.device, path);
        }
      }),
      Err(failure) => log::warn!("a change waits for the next start: {failure}"),
    }
  }

  // -------------------------------------------------------------------------
  // Which app fits which phone
  // -------------------------------------------------------------------------

  /// The phone for an app that came without one: the one that was used last.
  pub(super) fn usual_phone(&self) -> Result<String, Failure> {
    let all = self.library.list();
    let last = all
      .iter()
      .filter(|found| self.phones.find(&found.entry.phone).is_ok())
      .max_by_key(|found| found.entry.last_opened_at);
    match last {
      Some(found) => Ok(found.entry.phone.clone()),
      None => {
        let first = self.phones.first();
        first
          .map(|phone| phone.id)
          .map_err(|failure| Failure::other(failure.message))
      }
    }
  }

  /// The phone for an app that came to `near` and can go to another one. When
  /// `near` does not run it, that is a phone with the same way to the
  /// internet, which is made when there is none.
  pub(super) async fn phone_near(
    self: &Arc<Self>,
    near: &str,
    package: &str,
    label: &str,
    abis: &[String],
  ) -> Result<String, Failure> {
    let Err(refused) = self.check_processor(label, abis, near) else {
      return Ok(near.to_string());
    };
    let has_it = |id: &&String| self.library.on_phone(package, id).is_some();
    if let Some(known) = refused.phone_ids.iter().find(has_it) {
      return Ok(known.clone());
    }
    let phones = self.phones.list();
    if let Some(here) = phones.iter().find(|phone| phone.id == near) {
      let is_like = |phone: &&Record| {
        refused.phone_ids.contains(&phone.id)
          && phone.route == here.route
          && is_online(&phone.device()) == is_online(&here.device())
      };
      // The newest one.
      if let Some(known) = phones.iter().rfind(is_like) {
        return Ok(known.id.clone());
      }
    }
    let model = Model::for_old_apps();
    if refused.kind != FailureKind::WrongProcessor || !runs_on(abis, &model.device) {
      return Err(refused);
    }
    let near = near.to_string();
    self
      .write_phone(move |phones| phones.create_beside(&near, model))
      .await
      .map(|phone| phone.id)
      .map_err(|failure| Failure::other(failure.message))
  }

  /// Refuse an app that was not made for the processor of a phone. No
  /// download helps there.
  pub(super) fn check_processor(
    &self,
    label: &str,
    abis: &[String],
    phone: &str,
  ) -> Result<(), Failure> {
    let phones = self.phones.list();
    let runs_on = |phone: &Record| runs_on(abis, &phone.device());
    let Some(target) = phones.iter().find(|known| known.id == phone) else {
      return Err(Failure::not_found(
        "This phone is not in EmuFleet any more.",
      ));
    };
    if runs_on(target) {
      return Ok(());
    }
    let others: Vec<&Record> = phones.iter().filter(|known| runs_on(known)).collect();
    let names: Vec<String> = others.iter().map(|phone| phone.title()).collect();
    let help = if !names.is_empty() {
      format!("It runs on {}.", names.join(", "))
    } else if self::runs_on(abis, &Model::for_old_apps().device) {
      "None of your phones has a processor that it runs on.".to_string()
    } else {
      format!(
        "No model has a processor that it runs on. Look for a version for {}.",
        abi::FIRST
      )
    };
    let failure = Failure::new(
      FailureKind::WrongProcessor,
      format!(
        "{label} was not made for the processor of {}. {help}",
        target.title()
      ),
    );
    Err(Failure {
      phone_ids: others.iter().map(|phone| phone.id.clone()).collect(),
      ..failure
    })
  }

  /// Put an app on another phone too, without its data. Without a phone, a
  /// new one of the same model gets it.
  pub async fn duplicate(self: &Arc<Self>, id: &str, phone: Option<&str>) -> Result<App, Failure> {
    let found = self.library.find(id)?;
    let phone = match phone {
      Some(phone) => phone.to_string(),
      None => {
        let copy = self.duplicate_phone(&found.entry.phone, false).await;
        copy.map_err(|failure| Failure::other(failure.message))?.id
      }
    };
    self.put_on(id, &phone).await
  }

  async fn put_on(&self, id: &str, phone: &str) -> Result<App, Failure> {
    let found = self.library.find(id)?;
    let package = found.package.package.clone();
    if let Some(known) = self.library.on_phone(&package, phone) {
      return self.app(&known.id);
    }
    self.check_processor(&found.package.label, found.package.machine_code(), phone)?;
    let entry = Entry::new(super::files::new_entry_id(), phone, found.entry.options);
    let found = self
      .save(move |library| library.put_on(&package, &entry))
      .await?;
    self.tell(&found.entry.id);
    Ok(self.view(&found))
  }

  /// The names of the phones that go through this route.
  pub fn names_on_route(&self, route: &str) -> Vec<String> {
    self.phones.users_of(route)
  }

  /// What is wrong with the files of the phones and the apps.
  pub fn warnings(&self) -> Vec<String> {
    let all = [self.phones.warning(), self.library.warning()];
    all.into_iter().flatten().map(str::to_string).collect()
  }

  /// Nobody waits for the phones that move any more.
  pub(super) fn end_walks(&self) {
    let moved = self.walks.stop_all();
    if moved && let Err(failure) = self.phones.flush() {
      log::warn!("the last place of a phone was not saved: {failure}");
    }
  }
}

/// The paths that an open app has not got, as far as it could see them.
fn waits(with: &RunsWith, device: &Object, unseen: &[String]) -> Vec<String> {
  let mut all = values::differences(&with.device, device);
  all.retain(|path| !values::is_listed(unseen, path));
  all
}

/// Give a running app another way to the internet. When BareAPK has answered,
/// nothing of the app goes the old way any more, its web pages included.
async fn change_network(
  gateway: &str,
  driver: &Driver,
  session: &str,
  route: &Route,
  is_online: bool,
) -> Result<(), Failure> {
  let proxy = route::connect(gateway, route).await?;
  calls::set_network(driver, session, is_online, proxy.as_deref()).await?;
  if proxy.is_none() {
    route::disconnect(gateway);
  }
  Ok(())
}
