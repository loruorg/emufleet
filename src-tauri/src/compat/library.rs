//! The library: which apps there are, and what each one is set to.
//!
//! One JSON file, written atomically with one backup. A package holds its
//! copies, so an entry without files cannot be written down. A file that
//! cannot be read is kept aside ([`atomic_json::load_json`]) and reported.
//!
//! What a person asks for is on the disk before they hear that it worked.
//! What an app does, such as a start or a crash, counts at once and is
//! written a moment later ([`Library::note`]): a busy disk must not hold an
//! app back. A write never blocks a reader.

use super::adb;
use super::files::Build;
use super::model::{Failure, Options};
use crate::store::atomic_json;
use serde::{Deserialize, Deserializer, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

pub const FILE_NAME: &str = "library.json";
/// The longest name a person can give.
pub const MAX_NAME_CHARS: usize = 80;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
struct Contents {
  packages: Vec<Package>,
  /// Entries that a person removed and whose data may still be there. Only
  /// what is in this list is ever deleted at a start.
  #[serde(default)]
  removing: Vec<Removing>,
  /// Setup that a person has asked for and that is not over.
  #[serde(default)]
  setup: Option<Wish>,
}

impl Contents {
  /// The ports of every entry but `id`.
  fn adb_ports(&self, id: &str) -> BTreeSet<u16> {
    let entries = self.packages.iter().flat_map(|package| &package.copies);
    entries
      .filter(|entry| entry.id != id)
      .filter_map(|entry| entry.adb_port)
      .collect()
  }

  fn entry(&mut self, id: &str) -> Result<&mut Entry, Failure> {
    let mut entries = self.packages.iter_mut().flat_map(|p| &mut p.copies);
    entries
      .find(|entry| entry.id == id)
      .ok_or_else(Failure::unknown_app)
  }
}

/// What a person wants from setup, next to what the apps need. They have
/// accepted Google's license with it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Wish {
  /// Processor types.
  #[serde(default)]
  pub abis: BTreeSet<String>,
}

/// An entry on its way out.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Removing {
  pub package: String,
  pub id: String,
}

/// One app and all its entries. They share the files and the version.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Package {
  pub package: String,
  /// The app's own name.
  pub label: String,
  pub version: String,
  pub version_code: i64,
  /// Which build of the version it is, see [`Build::number`].
  #[serde(default)]
  pub build_number: u32,
  /// File names in the folder of the build. The base is first.
  pub files: Vec<String>,
  /// SHA-256 of the certificates of its maker. `None` when nobody could look.
  #[serde(default)]
  pub signers: Option<Vec<String>>,
  /// This build was made ready for fast starts.
  #[serde(default)]
  pub prepared: bool,
  /// The processor types that it has machine code for. `None` until BareAPK
  /// has looked.
  #[serde(default)]
  pub abis: Option<Vec<String>>,
  /// An agent added this build, so it runs only when somebody opens it.
  #[serde(default)]
  pub waits_for_open: bool,
  /// It has shown web pages, so it needs a browser.
  #[serde(default)]
  pub needs_browser: bool,
  pub copies: Vec<Entry>,
}

impl Package {
  /// The processor types that it has machine code for, as far as known.
  pub fn machine_code(&self) -> &[String] {
    self.abis.as_deref().unwrap_or_default()
  }

  pub fn build(&self) -> Build {
    Build {
      version_code: self.version_code,
      number: self.build_number,
    }
  }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Entry {
  /// Also the name of its data folder.
  pub id: String,
  /// The phone that it is on. Empty in a list of before there were phones.
  #[serde(default)]
  pub phone: String,
  /// The name a person gave. `None` shows the app's own.
  #[serde(default)]
  pub name: Option<String>,
  pub added_at: i64,
  #[serde(default)]
  pub last_opened_at: Option<i64>,
  #[serde(default)]
  pub options: Options,
  /// The port of [`adb`]. It stays when a person turns that off and on.
  #[serde(default)]
  pub adb_port: Option<u16>,
  #[serde(default, deserialize_with = "known_failure")]
  pub failure: Option<Failure>,
}

/// A failure of a kind that this version does not know is no reason to give
/// the whole list up.
fn known_failure<'de, D: Deserializer<'de>>(value: D) -> Result<Option<Failure>, D::Error> {
  let value = Option::<serde_json::Value>::deserialize(value)?;
  Ok(value.and_then(|value| serde_json::from_value(value).ok()))
}

impl Entry {
  pub fn new(id: String, phone: &str, options: Options) -> Self {
    Self {
      id,
      phone: phone.to_string(),
      name: None,
      added_at: now(),
      last_opened_at: None,
      options,
      adb_port: None,
      failure: None,
    }
  }
}

/// An entry together with the package it belongs to.
#[derive(Debug, Clone, PartialEq)]
pub struct Found {
  /// The package, with all its entries.
  pub package: Package,
  pub entry: Entry,
}

impl Found {
  pub fn name(&self) -> &str {
    self.entry.name.as_deref().unwrap_or(&self.package.label)
  }
}

/// Milliseconds since 1970.
pub fn now() -> i64 {
  chrono::Utc::now().timestamp_millis()
}

#[derive(Debug)]
pub struct Library {
  path: PathBuf,
  contents: Mutex<Contents>,
  /// Held during a write, so writes come one after the other.
  writing: Mutex<()>,
  /// Something in `contents` is not on the disk yet.
  dirty: AtomicBool,
  warning: Option<String>,
  /// Neither the file nor its backup could be read.
  is_lost: bool,
}

impl Library {
  pub fn open(folder: &Path) -> Arc<Self> {
    let path = folder.join(FILE_NAME);
    let backup = atomic_json::backup_path(&path);
    // A start that found the file damaged has moved it away. The next one
    // must not take that for an empty list.
    let was_missing = !path.exists() && backup.exists();
    if was_missing && let Err(error) = std::fs::copy(&backup, &path) {
      log::error!("the backup of the list of apps cannot be read: {error}");
    }
    let (contents, warning) =
      atomic_json::load_json::<Contents>(&path, &atomic_json::now_stamp()).into_parts();
    let warning = warning.map(|text| format!("The list of apps {text}"));
    if let Some(warning) = &warning {
      log::error!("{warning}");
    }
    let library = Self {
      path,
      is_lost: contents.is_none() && warning.is_some(),
      contents: Mutex::new(contents.unwrap_or_default()),
      writing: Mutex::default(),
      dirty: AtomicBool::new(warning.is_some()),
      warning,
    };
    // What came from the backup is the list now.
    if !library.is_lost {
      library.flush();
    }
    Arc::new(library)
  }

  /// Neither the file nor its backup could be read, so the list is empty.
  pub fn is_lost(&self) -> bool {
    self.is_lost
  }

  /// What was wrong with the file when it was read.
  pub fn warning(&self) -> Option<&str> {
    self.warning.as_deref()
  }

  fn lock(&self) -> MutexGuard<'_, Contents> {
    self.contents.lock().unwrap_or_else(PoisonError::into_inner)
  }

  /// Every entry, the oldest first.
  pub fn list(&self) -> Vec<Found> {
    let mut all: Vec<Found> = self.lock().packages.iter().flat_map(with_entries).collect();
    all.sort_by(|a, b| (a.entry.added_at, &a.entry.id).cmp(&(b.entry.added_at, &b.entry.id)));
    all
  }

  pub fn find(&self, id: &str) -> Result<Found, Failure> {
    self
      .lock()
      .packages
      .iter()
      .find_map(|package| {
        let entry = package.copies.iter().find(|entry| entry.id == id)?;
        Some(Found {
          package: package.clone(),
          entry: entry.clone(),
        })
      })
      .ok_or_else(Failure::unknown_app)
  }

  pub fn package(&self, name: &str) -> Option<Package> {
    let contents = self.lock();
    contents
      .packages
      .iter()
      .find(|p| p.package == name)
      .cloned()
  }

  pub fn packages(&self) -> Vec<Package> {
    self.lock().packages.clone()
  }

  /// Change the contents and write them. Nothing changes when the change or
  /// the write fails. `change` runs twice: for the file, and then for the
  /// memory, which can have news of [`Library::note`] by then.
  fn update<R>(&self, change: impl Fn(&mut Contents) -> Result<R, Failure>) -> Result<R, Failure> {
    let _one_write = self.writing.lock().unwrap_or_else(PoisonError::into_inner);
    let before = self.lock().clone();
    let mut next = before.clone();
    let result = change(&mut next)?;
    if next != before {
      self.write(&next)?;
      change(&mut self.lock())?;
    }
    Ok(result)
  }

  fn write(&self, contents: &Contents) -> Result<(), Failure> {
    let json = serde_json::to_vec_pretty(contents)
      .map_err(|error| Failure::other(format!("Could not save the list of apps: {error}")))?;
    atomic_json::write_bytes(&self.path, &json)
      .map_err(|error| Failure::io("save the list of apps", &self.path, &error))
  }

  /// Change an entry at once and write it a moment later.
  pub fn note(self: &Arc<Self>, id: &str, change: impl FnOnce(&mut Entry)) {
    {
      let mut contents = self.lock();
      let mut entries = contents.packages.iter_mut().flat_map(|p| &mut p.copies);
      let Some(entry) = entries.find(|entry| entry.id == id) else {
        return;
      };
      change(entry);
    }
    self.write_soon();
  }

  fn write_soon(self: &Arc<Self>) {
    // One write takes everything that has changed until it begins.
    if !self.dirty.swap(true, Ordering::SeqCst) {
      let library = self.clone();
      tauri::async_runtime::spawn_blocking(move || library.flush());
    }
  }

  /// Write what is not on the disk yet.
  pub fn flush(&self) {
    let _one_write = self.writing.lock().unwrap_or_else(PoisonError::into_inner);
    if !self.dirty.swap(false, Ordering::SeqCst) {
      return;
    }
    let contents = self.lock().clone();
    if let Err(failure) = self.write(&contents) {
      log::warn!("{failure} {}", failure.detail.clone().unwrap_or_default());
    }
  }

  /// Put a package in, or replace the version of a known one. Its entries stay,
  /// and the new ones come next to them.
  /// It counts as not prepared. With `wants_setup`, setup is wanted from the
  /// same moment.
  pub fn put(&self, package: Package, wants_setup: bool) -> Result<(), Failure> {
    self.update(|contents| {
      if wants_setup {
        contents.setup.get_or_insert_default();
      }
      let package = package.clone();
      match contents
        .packages
        .iter_mut()
        .find(|known| known.package == package.package)
      {
        Some(known) => {
          let mut copies = std::mem::take(&mut known.copies);
          copies.extend(package.copies);
          *known = Package {
            needs_browser: known.needs_browser,
            copies,
            ..package
          };
        }
        None => contents.packages.push(package),
      }
      Ok(())
    })
  }

  /// Put a known package on one more phone. `options` are those of an entry on
  /// another phone, when the person had one in mind.
  pub fn put_on(&self, package: &str, entry: &Entry) -> Result<Found, Failure> {
    self.update(|contents| {
      let package = contents
        .packages
        .iter_mut()
        .find(|known| known.package == package)
        .ok_or_else(Failure::unknown_app)?;
      if !package.copies.iter().any(|known| known.id == entry.id) {
        package.copies.push(entry.clone());
      }
      Ok(Found {
        package: package.clone(),
        entry: entry.clone(),
      })
    })
  }

  /// The entry of a package on a phone.
  pub fn on_phone(&self, package: &str, phone: &str) -> Option<Entry> {
    let package = self.package(package)?;
    package
      .copies
      .into_iter()
      .find(|entry| entry.phone == phone)
  }

  /// Every entry on a phone, the oldest first.
  pub fn all_on(&self, phone: &str) -> Vec<Found> {
    let mut all = self.list();
    all.retain(|found| found.entry.phone == phone);
    all
  }

  /// Give each entry that has no phone one of its own: the first phone that
  /// has the same way to the internet and not the same app. `place` makes one
  /// more when there is none.
  pub fn move_in(
    &self,
    phones: &[String],
    mut place: impl FnMut(&OldNetwork) -> Result<String, Failure>,
  ) -> Result<(), Failure> {
    let is_homeless = |entry: &Entry| !phones.contains(&entry.phone);
    let mut all = self.list();
    if !all.iter().any(|found| is_homeless(&found.entry)) {
      return Ok(());
    }
    let networks = old_networks(&self.path);
    let mut homes: Vec<(OldNetwork, String, BTreeSet<String>)> = Vec::new();
    let mut moves: BTreeMap<String, String> = BTreeMap::new();
    all.retain(|found| is_homeless(&found.entry));
    for Found { package, entry } in all {
      let network = networks.get(&entry.id).cloned().unwrap_or_default();
      let fits = |(known, _, apps): &&mut (OldNetwork, String, BTreeSet<String>)| {
        *known == network && !apps.contains(&package.package)
      };
      let phone = if let Some((_, phone, apps)) = homes.iter_mut().find(fits) {
        apps.insert(package.package);
        phone.clone()
      } else {
        let phone = place(&network)?;
        homes.push((network, phone.clone(), BTreeSet::from([package.package])));
        phone
      };
      moves.insert(entry.id, phone);
    }
    self.update(|contents| {
      for entry in contents.packages.iter_mut().flat_map(|p| &mut p.copies) {
        if let Some(phone) = moves.get(&entry.id) {
          entry.phone.clone_from(phone);
        }
      }
      Ok(())
    })
  }

  pub fn edit(&self, id: &str, change: impl Fn(&mut Entry)) -> Result<Found, Failure> {
    self.update(|contents| {
      let package = contents
        .packages
        .iter_mut()
        .find(|package| package.copies.iter().any(|entry| entry.id == id))
        .ok_or_else(Failure::unknown_app)?;
      let entry = package
        .copies
        .iter_mut()
        .find(|entry| entry.id == id)
        .ok_or_else(Failure::unknown_app)?;
      change(entry);
      let entry = entry.clone();
      Ok(Found {
        package: package.clone(),
        entry,
      })
    })
  }

  /// Set the options of an entry. One that adb may connect to has a port from
  /// now on, so a person sees the address before the app is open.
  pub fn set_options(&self, id: &str, options: &Options) -> Result<(), Failure> {
    self.update(|contents| {
      let taken = contents.adb_ports(id);
      let entry = contents.entry(id)?;
      if options.adb {
        entry.adb_port = Some(adb::port(entry.adb_port, &taken, |_| true)?);
      }
      entry.options = options.clone();
      Ok(())
    })
  }

  /// The port for a start of an entry, which nobody else listens on.
  pub fn adb_port(self: &Arc<Self>, id: &str) -> Result<u16, Failure> {
    let (own, taken) = {
      let mut contents = self.lock();
      let taken = contents.adb_ports(id);
      (contents.entry(id)?.adb_port, taken)
    };
    let port = adb::port(own, &taken, adb::is_free)?;
    if own != Some(port) {
      self.note(id, |entry| entry.adb_port = Some(port));
    }
    Ok(port)
  }

  /// Give an entry a name. An empty one brings the app's own name back.
  pub fn rename(&self, id: &str, name: &str) -> Result<Found, Failure> {
    let name: String = name.trim().chars().take(MAX_NAME_CHARS).collect();
    self.edit(id, |entry| {
      entry.name = (!name.is_empty()).then(|| name.clone());
    })
  }

  /// Say what BareAPK knows about a build. It changes nothing when the app is
  /// gone or has another build by now.
  pub fn describe(
    &self,
    package: &str,
    build: Build,
    label: &str,
    signers: Option<&[String]>,
    abis: Option<&[String]>,
  ) -> Result<(), Failure> {
    self.update(|contents| {
      let known = contents
        .packages
        .iter_mut()
        .find(|known| known.package == package && known.build() == build);
      if let Some(known) = known {
        known.label = label.to_string();
        known.signers = signers.map(<[String]>::to_vec);
        known.abis = abis.map(<[String]>::to_vec);
      }
      Ok(())
    })
  }

  /// A person has added a build that is here already.
  pub fn is_wanted(&self, package: &str, build: Build, wants_setup: bool) -> Result<(), Failure> {
    self.update(|contents| {
      if wants_setup {
        contents.setup.get_or_insert_default();
      }
      let mut packages = contents.packages.iter_mut();
      let known = packages.find(|known| known.package == package && known.build() == build);
      if let Some(known) = known {
        known.waits_for_open = false;
      }
      Ok(())
    })
  }

  /// A good start of an entry, with this build. It clears the failure of an
  /// earlier one.
  pub fn is_opened(self: &Arc<Self>, id: &str, build: Option<Build>) {
    self.note(id, |entry| {
      entry.last_opened_at = Some(now());
      entry.failure = None;
    });
    if let (Ok(found), Some(build)) = (self.find(id), build)
      && found.package.waits_for_open
    {
      self.note_build(&found.package.package, build, |known| {
        known.waits_for_open = false;
      });
    }
  }

  /// What a person wants from setup, until it is there.
  pub fn wish(&self) -> Option<Wish> {
    self.lock().setup.clone()
  }

  /// A person wants setup, and maybe the libraries for one more processor
  /// type.
  pub fn want_setup(self: &Arc<Self>, abi: Option<&str>) {
    {
      let mut contents = self.lock();
      let wish = contents.setup.get_or_insert_default();
      wish.abis.extend(abi.map(str::to_string));
    }
    self.write_soon();
  }

  /// Setup is over, or a person has stopped it.
  pub fn forget_wish(self: &Arc<Self>) {
    if self.lock().setup.take().is_some() {
      self.write_soon();
    }
  }

  /// Remember that a build was made ready for fast starts.
  pub fn is_prepared(self: &Arc<Self>, package: &str, build: Build) {
    self.note_build(package, build, |known| known.prepared = true);
  }

  /// An app has shown a web page.
  pub fn needs_browser(self: &Arc<Self>, package: &str, build: Build) {
    self.note_build(package, build, |known| known.needs_browser = true);
  }

  /// Change a build at once and write it a moment later. Nothing changes when
  /// the app has another one by now.
  fn note_build(self: &Arc<Self>, package: &str, build: Build, change: impl FnOnce(&mut Package)) {
    {
      let mut contents = self.lock();
      let mut packages = contents.packages.iter_mut();
      let known = packages.find(|known| known.package == package && known.build() == build);
      let Some(known) = known else {
        return;
      };
      change(known);
    }
    self.write_soon();
  }

  /// A person removes this entry. From now on its data may go, also after a
  /// crash. The entry stays until [`Library::remove`].
  pub fn begin_removal(&self, id: &str) -> Result<Found, Failure> {
    let found = self.find(id)?;
    let removing = Removing {
      package: found.package.package.clone(),
      id: id.to_string(),
    };
    self.update(|contents| {
      if !contents.removing.contains(&removing) {
        contents.removing.push(removing.clone());
      }
      Ok(())
    })?;
    Ok(found)
  }

  /// Its data could not go, so the entry stays.
  pub fn cancel_removal(&self, id: &str) -> Result<(), Failure> {
    self.update(|contents| {
      contents.removing.retain(|removing| removing.id != id);
      Ok(())
    })
  }

  /// The data of a removed entry is gone.
  pub fn is_removed(self: &Arc<Self>, id: &str) {
    self.lock().removing.retain(|removing| removing.id != id);
    self.write_soon();
  }

  /// Removals that are not over.
  pub fn removing(&self) -> Vec<Removing> {
    self.lock().removing.clone()
  }

  /// Drop an entry. The package goes with its last one.
  pub fn remove(&self, id: &str) -> Result<(), Failure> {
    self.update(|contents| {
      for package in &mut contents.packages {
        package.copies.retain(|entry| entry.id != id);
      }
      contents
        .packages
        .retain(|package| !package.copies.is_empty());
      Ok(())
    })
  }

  /// Clear each failure that `is_over` accepts. Answers the changed entries.
  pub fn clear_failures(self: &Arc<Self>, is_over: impl Fn(&Failure) -> bool) -> Vec<String> {
    let mut changed = Vec::new();
    for entry in self.lock().packages.iter_mut().flat_map(|p| &mut p.copies) {
      if entry.failure.as_ref().is_some_and(&is_over) {
        entry.failure = None;
        changed.push(entry.id.clone());
      }
    }
    if !changed.is_empty() {
      self.write_soon();
    }
    changed
  }
}

/// How an app went to the internet before there were phones.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(
  tag = "kind",
  rename_all = "snake_case",
  rename_all_fields = "camelCase"
)]
pub enum OldNetwork {
  #[default]
  Computer,
  Off,
  Route {
    route_id: String,
  },
}

/// The network of each entry in a file of before there were phones.
fn old_networks(path: &Path) -> BTreeMap<String, OldNetwork> {
  #[derive(Deserialize)]
  struct File {
    packages: Vec<OldPackage>,
  }
  #[derive(Deserialize)]
  struct OldPackage {
    copies: Vec<OldEntry>,
  }
  #[derive(Deserialize)]
  struct OldEntry {
    id: String,
    #[serde(default)]
    options: OldOptions,
  }
  #[derive(Default, Deserialize)]
  #[serde(default)]
  struct OldOptions {
    network: OldNetwork,
  }
  let file = std::fs::read(path).ok();
  let file = file.and_then(|bytes| serde_json::from_slice::<File>(&bytes).ok());
  let packages = file.into_iter().flat_map(|file| file.packages);
  let entries = packages.flat_map(|package| package.copies);
  entries
    .map(|entry| (entry.id, entry.options.network))
    .collect()
}

fn with_entries(package: &Package) -> Vec<Found> {
  package
    .copies
    .iter()
    .map(|entry| Found {
      package: package.clone(),
      entry: entry.clone(),
    })
    .collect()
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::compat::model::{FailureKind, Theme};

  fn package(name: &str, code: i64, ids: &[&str]) -> Package {
    Package {
      package: name.into(),
      label: "Notes".into(),
      version: format!("{code}.0"),
      version_code: code,
      build_number: 0,
      files: vec!["base.apk".into()],
      signers: None,
      prepared: false,
      abis: None,
      waits_for_open: false,
      needs_browser: false,
      copies: ids
        .iter()
        .enumerate()
        .map(|(index, id)| Entry {
          added_at: index as i64,
          ..Entry::new((*id).into(), &format!("phone {index}"), Options::default())
        })
        .collect(),
    }
  }

  #[test]
  fn each_entry_has_a_port_of_its_own_and_keeps_it() {
    let folder = tempfile::tempdir().expect("folder");
    let library = Library::open(folder.path());
    library
      .put(package("org.a", 1, &["x", "y"]), false)
      .expect("put");
    let port = |id: &str| library.find(id).expect("entry").entry.adb_port;
    let set = |id: &str, adb: bool| {
      let options = Options {
        adb,
        ..Options::default()
      };
      library.set_options(id, &options).expect("options");
      port(id)
    };
    assert_eq!(set("x", false), None);
    let first = set("x", true);
    let second = set("y", true);
    assert!(first.is_some() && second.is_some() && first != second);
    // A test script that names the address still finds the app later.
    assert_eq!(set("x", false), first);
    assert_eq!(set("x", true), first);
    assert!(library.set_options("gone", &Options::default()).is_err());
  }

  #[test]
  fn entries_survive_a_restart_and_an_update_of_the_app() {
    let folder = tempfile::tempdir().expect("folder");
    let library = Library::open(folder.path());
    library
      .put(package("org.a", 1, &["x"]), false)
      .expect("put");
    library
      .edit("x", |entry| entry.options.theme = Theme::Dark)
      .expect("edit");
    let options = library.find("x").expect("x").entry.options;
    let second = Entry::new("y".into(), "other", options);
    let found = library.put_on("org.a", &second).expect("put on");
    assert_eq!((found.name(), &found.entry), ("Notes", &second));
    assert!(library.on_phone("org.a", "other").is_some());
    assert!(library.on_phone("org.a", "third").is_none());
    library
      .put(package("org.a", 2, &[]), false)
      .expect("update");

    let again = Library::open(folder.path());
    assert_eq!(again.warning(), None);
    let ids: Vec<_> = again.list().into_iter().map(|f| f.entry.id).collect();
    assert_eq!(ids, ["x", "y"]);
    let found = again.find("x").expect("x");
    assert_eq!(found.package.version_code, 2);
    assert_eq!(found.entry.options.theme, Theme::Dark);
  }

  #[test]
  fn an_old_list_moves_to_phones_and_keeps_its_routes() {
    let folder = tempfile::tempdir().expect("folder");
    let path = folder.path().join(FILE_NAME);
    let entry = |id: &str, at: u32, network: serde_json::Value| serde_json::json!({ "id": id, "addedAt": at, "options": { "network": network, "sound": false } });
    let route = serde_json::json!({ "kind": "route", "routeId": "r1" });
    let here = serde_json::json!({ "kind": "computer" });
    let of = |name: &str, copies: Vec<serde_json::Value>| {
      serde_json::json!({
        "package": name, "label": name, "version": "1", "versionCode": 1,
        "files": ["base.apk"], "copies": copies,
      })
    };
    let old = serde_json::json!({ "packages": [
      of("org.a", vec![entry("a1", 1, here.clone()), entry("a2", 2, here.clone())]),
      of("org.b", vec![entry("b1", 3, here), entry("b2", 4, route)]),
    ]});
    std::fs::write(&path, old.to_string()).expect("write");

    let library = Library::open(folder.path());
    let mut made = Vec::new();
    library
      .move_in(&[], |network| {
        made.push(network.clone());
        Ok(format!("phone {}", made.len()))
      })
      .expect("move in");
    let phone = |id: &str| library.find(id).expect("entry").entry.phone;
    // One phone for all, one for the second copy, one behind the proxy.
    assert_eq!(
      (phone("a1"), phone("b1")),
      ("phone 1".into(), "phone 1".into())
    );
    assert_eq!(phone("a2"), "phone 2");
    assert_eq!(phone("b2"), "phone 3");
    let routed = OldNetwork::Route {
      route_id: "r1".into(),
    };
    assert_eq!(made, [OldNetwork::Computer, OldNetwork::Computer, routed]);
    assert!(!library.find("a1").expect("a1").entry.options.sound);

    // The next start has nothing to move.
    let known = ["phone 1", "phone 2", "phone 3"].map(String::from);
    let again = Library::open(folder.path());
    let none = |_: &OldNetwork| panic!("nothing to move");
    again.move_in(&known, none).expect("again");
    assert_eq!(again.find("b2").expect("b2").entry.phone, "phone 3");
  }

  #[test]
  fn a_package_goes_with_its_last_entry() {
    let folder = tempfile::tempdir().expect("folder");
    let library = Library::open(folder.path());
    library
      .put(package("org.a", 1, &["x", "y"]), false)
      .expect("put");
    library.remove("x").expect("remove");
    assert!(library.package("org.a").is_some());
    library.remove("y").expect("remove");
    assert_eq!(library.package("org.a"), None);
    assert_eq!(
      library.find("y").expect_err("gone").kind,
      FailureKind::NotFound
    );
  }

  #[test]
  fn an_empty_name_brings_the_own_name_back() {
    let folder = tempfile::tempdir().expect("folder");
    let library = Library::open(folder.path());
    library
      .put(package("org.a", 1, &["x"]), false)
      .expect("put");
    assert_eq!(library.rename("x", "  Work ").expect("name").name(), "Work");
    assert_eq!(library.rename("x", " ").expect("reset").name(), "Notes");
    let long = "é".repeat(200);
    let name = library.rename("x", &long).expect("long");
    assert_eq!(name.name().chars().count(), MAX_NAME_CHARS);
  }

  #[test]
  fn a_damaged_file_is_kept_and_reported() {
    let folder = tempfile::tempdir().expect("folder");
    let path = folder.path().join(FILE_NAME);
    std::fs::write(&path, "{ broken").expect("write");
    let library = Library::open(folder.path());
    assert!(
      library
        .warning()
        .is_some_and(|text| text.contains("corrupt"))
    );
    assert!(library.is_lost());
    library
      .put(package("org.a", 1, &["x"]), false)
      .expect("put");
    let kept = std::fs::read_dir(folder.path())
      .expect("list")
      .flatten()
      .find(|entry| entry.file_name().to_string_lossy().contains("corrupt"))
      .expect("the damaged file is still there");
    assert_eq!(
      std::fs::read_to_string(kept.path()).expect("read"),
      "{ broken"
    );
  }

  #[test]
  fn a_write_that_fails_changes_nothing() {
    let folder = tempfile::tempdir().expect("folder");
    let library = Library::open(folder.path());
    library
      .put(package("org.a", 1, &["x"]), false)
      .expect("put");
    // A folder in place of the file: the rename onto it cannot work.
    std::fs::remove_file(folder.path().join(FILE_NAME)).expect("remove");
    std::fs::create_dir_all(folder.path().join(FILE_NAME).join("in")).expect("block");
    assert!(library.remove("x").is_err());
    assert!(library.find("x").is_ok());
  }

  #[test]
  fn only_failures_that_are_over_are_cleared() {
    let folder = tempfile::tempdir().expect("folder");
    let library = Library::open(folder.path());
    library
      .put(package("org.a", 1, &["x", "y"]), false)
      .expect("put");
    let fail =
      |id: &str, kind| library.note(id, |entry| entry.failure = Some(Failure::new(kind, "no")));
    fail("x", FailureKind::SetupNeeded);
    fail("y", FailureKind::Crashed);
    let changed = library.clear_failures(|failure| failure.kind == FailureKind::SetupNeeded);
    assert_eq!(changed, ["x"]);
    assert!(library.find("y").expect("y").entry.failure.is_some());
  }

  #[test]
  fn a_note_counts_at_once_and_reaches_the_disk() {
    let folder = tempfile::tempdir().expect("folder");
    let library = Library::open(folder.path());
    library
      .put(package("org.a", 1, &["x"]), false)
      .expect("put");
    library.note("x", |entry| entry.last_opened_at = Some(5));
    library.note("gone", |entry| entry.last_opened_at = Some(6));
    let opened = |library: &Library| library.find("x").expect("x").entry.last_opened_at;
    assert_eq!(opened(&library), Some(5));
    // A change that is written meanwhile does not lose it.
    library.rename("x", "Work").expect("rename");
    assert_eq!(opened(&library), Some(5));
    library.flush();
    assert_eq!(opened(&Library::open(folder.path())), Some(5));
  }

  #[test]
  fn news_about_an_old_version_changes_nothing() {
    let build = |version_code| Build {
      version_code,
      number: 0,
    };
    let folder = tempfile::tempdir().expect("folder");
    let library = Library::open(folder.path());
    library
      .put(package("org.a", 2, &["x"]), false)
      .expect("put");
    library
      .describe("org.a", build(1), "Old", None, None)
      .expect("old");
    library
      .describe("org.b", build(1), "Gone", None, None)
      .expect("gone");
    assert_eq!(library.find("x").expect("x").name(), "Notes");
    assert_eq!(library.packages().len(), 1);
    let signers = ["aa".to_string()];
    library
      .describe("org.a", build(2), "New", Some(&signers), None)
      .expect("new");
    let found = library.find("x").expect("x");
    assert_eq!(found.name(), "New");
    assert_eq!(found.package.signers.as_deref(), Some(&signers[..]));

    // Another build of the same version is another one too.
    let next = Build {
      version_code: 2,
      number: 1,
    };
    library.is_prepared("org.a", next);
    let package = library.package("org.a").expect("package");
    assert!(!package.prepared);
    library.is_prepared("org.a", build(2));
    let package = library.package("org.a").expect("package");
    assert!(package.prepared);
  }

  #[test]
  fn a_removal_is_remembered_until_the_data_is_gone() {
    let folder = tempfile::tempdir().expect("folder");
    let library = Library::open(folder.path());
    library
      .put(package("org.a", 1, &["x"]), false)
      .expect("put");
    library.begin_removal("x").expect("begin");
    let again = Library::open(folder.path());
    assert_eq!(again.removing().len(), 1);
    assert!(again.find("x").is_ok());
    library.remove("x").expect("remove");
    library.is_removed("x");
    library.flush();
    assert_eq!(Library::open(folder.path()).removing(), []);
  }

  #[test]
  fn a_failure_of_a_new_kind_costs_only_itself() {
    let folder = tempfile::tempdir().expect("folder");
    let library = Library::open(folder.path());
    library
      .put(package("org.a", 1, &["x"]), false)
      .expect("put");
    let path = folder.path().join(FILE_NAME);
    let text = std::fs::read_to_string(&path).expect("read");
    let text = text.replace(
      "\"failure\": null",
      "\"failure\": { \"kind\": \"from_the_future\", \"message\": \"?\" }",
    );
    std::fs::write(&path, text).expect("write");
    let again = Library::open(folder.path());
    assert_eq!(again.warning(), None);
    assert_eq!(again.find("x").expect("x").entry.failure, None);
  }

  #[test]
  fn a_wish_for_setup_is_kept_until_it_is_over() {
    let folder = tempfile::tempdir().expect("folder");
    let library = Library::open(folder.path());
    assert_eq!(library.wish(), None);
    // The app and the wish are on the disk together.
    library.put(package("org.a", 1, &["x"]), true).expect("put");
    let library = Library::open(folder.path());
    assert_eq!(library.wish(), Some(Wish::default()));
    library.want_setup(Some("x86_64"));
    library.want_setup(None);
    library.flush();
    let library = Library::open(folder.path());
    let wish = library.wish().expect("wish");
    assert!(wish.abis.contains("x86_64"));
    library.forget_wish();
    library.flush();
    assert_eq!(Library::open(folder.path()).wish(), None);
  }

  #[test]
  fn an_app_of_an_agent_waits_until_this_build_was_opened() {
    let folder = tempfile::tempdir().expect("folder");
    let library = Library::open(folder.path());
    let mut app = package("org.a", 1, &["x"]);
    app.waits_for_open = true;
    let build = app.build();
    library.put(app.clone(), false).expect("put");
    let waits = || library.package("org.a").expect("package").waits_for_open;
    let other = Build {
      version_code: 2,
      number: 0,
    };
    library.is_opened("x", Some(other));
    assert!(waits());
    library.is_opened("x", Some(build));
    assert!(!waits());
    // An update by an agent waits again, and a person ends that.
    library.put(app, false).expect("update");
    assert!(waits());
    library.is_wanted("org.a", build, false).expect("wanted");
    assert!(!waits());
  }

  /// Until 0.4.0 an app could open in an emulator.
  #[test]
  fn an_app_of_an_emulator_opens_on_this_computer() {
    let folder = tempfile::tempdir().expect("folder");
    let old = serde_json::json!({
      "packages": [{
        "package": "org.a",
        "label": "Notes",
        "version": "1.0",
        "versionCode": 1,
        "files": ["base.apk"],
        "onDevices": { "d1": "2026-12-31 10:00:00" },
        "copies": [{
          "id": "x",
          "addedAt": 1,
          "options": { "target": { "kind": "device", "deviceId": "d1" }, "theme": "dark" },
          "failure": { "kind": "device_missing", "message": "The emulator is gone." },
        }],
      }],
    });
    std::fs::write(folder.path().join(FILE_NAME), old.to_string()).expect("write");
    let library = Library::open(folder.path());
    assert_eq!(library.warning(), None);
    let entry = library.find("x").expect("x").entry;
    let options = Options {
      theme: Theme::Dark,
      ..Options::default()
    };
    assert_eq!((entry.options, entry.failure), (options, None));
  }
}
