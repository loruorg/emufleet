//! Add an app to a phone, and remove it.

use super::apk::{self, Facts, file_name};
use super::calls;
use super::engine::{Engine, blocking};
use super::files::{Build, are_all_among, new_entry_id};
use super::host::Change;
use super::library::{Entry, Package};
use super::model::{Added, AppState, Failure, FailureKind, Options, Outcome};
use std::path::PathBuf;
use std::sync::Arc;
use tokio::sync::MutexGuard;

/// Where an app goes.
#[derive(Debug)]
pub(super) enum To {
  /// To this phone and no other one.
  Phone(String),
  /// To this phone, or to the one that was used last. An app that it does not
  /// run goes to another one.
  Near(Option<String>),
}

impl Engine {
  /// Add an app from its files to a phone, or to the one that was used last. A
  /// newer version, or another build of the same one, updates every entry: all
  /// phones have the same version.
  ///
  /// With `set_up`, a person added it where Google's license shows: what the
  /// app needs comes at once, and its first start is prepared.
  pub async fn add(
    self: &Arc<Self>,
    paths: Vec<PathBuf>,
    set_up: bool,
    phone: Option<String>,
  ) -> Result<Added, Failure> {
    let to = phone.map_or(To::Near(None), To::Phone);
    self.add_to(paths, set_up, to).await
  }

  /// The same for an app that a person drops while they look at a phone. It
  /// goes there, or to another phone when that one does not run it.
  pub async fn add_near(
    self: &Arc<Self>,
    paths: Vec<PathBuf>,
    set_up: bool,
    phone: Option<String>,
  ) -> Result<Added, Failure> {
    self.add_to(paths, set_up, To::Near(phone)).await
  }

  async fn add_to(
    self: &Arc<Self>,
    paths: Vec<PathBuf>,
    set_up: bool,
    to: To,
  ) -> Result<Added, Failure> {
    // The caller can go away. A copy that has begun is finished.
    let engine = self.clone();
    tauri::async_runtime::spawn(async move { engine.take_in(paths, set_up, to).await })
      .await
      .map_err(|error| Failure::other("The app was not added.").detail(error.to_string()))?
  }

  pub(super) async fn take_in(
    self: &Arc<Self>,
    files: Vec<PathBuf>,
    set_up: bool,
    to: To,
  ) -> Result<Added, Failure> {
    if files.is_empty() {
      return Err(Failure::not_found("Choose an Android app."));
    }
    if let Some(missing) = files.iter().find(|file| !file.is_file()) {
      return Err(Failure::not_found(format!(
        "{} is not there.",
        file_name(missing)
      )));
    }
    // Before the lock: a file that takes long to read holds nobody up.
    let facts = self.facts(&files).await?;
    let abis = facts.abis.as_deref().unwrap_or_default();
    let adding = self.adding.lock().await;
    let phone = match to {
      To::Phone(phone) => {
        self.check_processor(&facts.label, abis, &phone)?;
        phone
      }
      // With the lock, several apps of one drop share a new phone.
      To::Near(phone) => {
        let near = phone.map_or_else(|| self.usual_phone(), Ok)?;
        self
          .phone_near(&near, &facts.package, &facts.label, abis)
          .await?
      }
    };
    let known = self.library.package(&facts.package);
    let is_new = self.library.on_phone(&facts.package, &phone).is_none();
    let entry = Entry::new(new_entry_id(), &phone, Options::default());
    if let Some(known) = &known {
      if facts.version_code < known.version_code {
        return Err(Failure::other(format!(
          "{} {} is older than version {}, which you have. Remove the app first to go back.",
          known.label, facts.version, known.version
        )));
      }
      if facts.version_code == known.version_code && self.has_all(known, &files).await? {
        if set_up {
          self.want(known).await?;
        }
        if !is_new {
          return self.added(&facts.package, &phone, Outcome::Exists);
        }
        let package = facts.package.clone();
        self
          .save(move |library| library.put_on(&package, &entry))
          .await?;
        self.tell_all(&facts.package);
        return self.added(&facts.package, &phone, Outcome::Added);
      }
      self.check_maker(known, &facts).await?;
    }

    let (package, version_code) = (facts.package.clone(), facts.version_code);
    let (build, names) = {
      let (folders, package) = (self.folders.clone(), package.clone());
      blocking(move || folders.store(&package, version_code, &files)).await??
    };
    let next = Package {
      package: facts.package,
      label: facts.label,
      version: facts.version,
      version_code,
      build_number: build.number,
      files: names,
      signers: facts.maker.map(|maker| maker.signers),
      prepared: false,
      abis: facts.abis,
      waits_for_open: !set_up,
      needs_browser: false,
      copies: if is_new { vec![entry] } else { Vec::new() },
    };
    let wants_setup = set_up && self.lacks_something(next.machine_code()).await;
    let put = self.save(move |library| library.put(next, wants_setup));
    if let Err(failure) = put.await {
      let files = self.folders.clone();
      let name = package.clone();
      if let Err(error) | Ok(Err(error)) = blocking(move || files.discard_build(&name, build)).await
      {
        log::warn!("could not remove files that nobody needs: {error}");
      }
      return Err(failure);
    }
    if wants_setup {
      self.go_on(None);
    }
    self.forget_icon(&package);
    for entry in self
      .library
      .package(&package)
      .into_iter()
      .flat_map(|p| p.copies)
    {
      self.forget_size(&entry.id);
    }
    match facts.icon {
      Some(png) => self.set_icon(&package, build, &png),
      None => self.tell_all(&package),
    }
    self.discard_old_builds(&package, &adding).await;
    if set_up && !wants_setup {
      self.prepare_soon(&package);
    }
    self.added(
      &package,
      &phone,
      if is_new {
        Outcome::Added
      } else {
        Outcome::Updated
      },
    )
  }

  /// A person has added an app that is here already, maybe from an agent.
  async fn want(self: &Arc<Self>, known: &Package) -> Result<(), Failure> {
    let wants_setup = self.lacks_something(known.machine_code()).await;
    let (package, build) = (known.package.clone(), known.build());
    self
      .save(move |library| library.is_wanted(&package, build, wants_setup))
      .await?;
    if wants_setup {
      self.go_on(None);
    } else {
      self.prepare_soon(&known.package);
    }
    Ok(())
  }

  fn prepare_soon(self: &Arc<Self>, package: &str) {
    let (engine, package) = (self.clone(), package.to_string());
    tauri::async_runtime::spawn(async move { engine.prepare_once(&package).await });
  }

  fn added(&self, package: &str, phone: &str, outcome: Outcome) -> Result<Added, Failure> {
    let entry = self
      .library
      .on_phone(package, phone)
      .ok_or_else(Failure::unknown_app)?;
    Ok(Added {
      app: self.app(&entry.id)?,
      outcome,
    })
  }

  /// The app has each of these files already. A part of them is no news too.
  async fn has_all(&self, known: &Package, files: &[PathBuf]) -> Result<bool, Failure> {
    let Ok(here) = self
      .folders
      .files(&known.package, known.build(), &known.files)
    else {
      return Ok(false);
    };
    let files = files.to_vec();
    blocking(move || are_all_among(&files, &here)).await
  }

  /// Refuse a version from somebody else: it would get all data of the app.
  async fn check_maker(&self, known: &Package, new: &Facts) -> Result<(), Failure> {
    let was_opened = known
      .copies
      .iter()
      .any(|entry| entry.last_opened_at.is_some());
    let Some(maker) = &new.maker else {
      // Nobody can look at a signature before setup, and there is no data.
      return if was_opened || known.signers.is_some() {
        Err(calls::setup_needed())
      } else {
        Ok(())
      };
    };
    let old = match &known.signers {
      Some(signers) => Some(signers.clone()),
      None => self.signers_of(known).await,
    };
    let is_same = match &old {
      Some(old) => maker.may_replace(old),
      None => !was_opened,
    };
    if is_same {
      return Ok(());
    }
    Err(Failure::other(
      "This app is from another maker than the one you have. Remove that one first.",
    ))
  }

  /// Who made the version that is here.
  async fn signers_of(&self, known: &Package) -> Option<Vec<String>> {
    let files = self
      .folders
      .files(&known.package, known.build(), &known.files)
      .ok()?;
    let driver = self.driver().await.ok()?;
    let maker = calls::inspect(&driver, &files).await.ok()?.maker()?;
    Some(maker.signers)
  }

  /// What the files are. BareAPK knows best and draws the icon. Before setup
  /// EmuFleet reads them itself.
  async fn facts(&self, files: &[PathBuf]) -> Result<Facts, Failure> {
    if self.programs.find().is_some() {
      let read = match self.driver().await {
        Ok(driver) => calls::inspect(&driver, files).await,
        Err(failure) => Err(failure),
      };
      match read {
        Ok(app) => {
          let (icon, maker) = (app.icon(), app.maker());
          return Ok(Facts {
            version: if app.version_name.is_empty() {
              app.version_code.to_string()
            } else {
              app.version_name
            },
            package: app.package,
            label: app.label,
            version_code: app.version_code,
            icon,
            maker,
            abis: app.abis,
          });
        }
        Err(failure) if failure.kind == FailureKind::NotAnApp => {
          log::info!("bareapk does not take a file: {:?}", failure.detail);
        }
        Err(failure) => log::warn!("bareapk could not read an app: {failure}"),
      }
    }
    let files = files.to_vec();
    blocking(move || apk::read(&files)).await?
  }

  /// Get what only BareAPK can read of apps that were added before setup: the
  /// name, the picture and the processor types.
  pub(super) async fn fill_in(self: &Arc<Self>) {
    for package in self.library.packages() {
      if package.abis.is_some() {
        continue;
      }
      let Ok(files) = self
        .folders
        .files(&package.package, package.build(), &package.files)
      else {
        continue;
      };
      let Ok(driver) = self.driver().await else {
        return;
      };
      let app = match calls::inspect(&driver, &files).await {
        Ok(app) => app,
        Err(failure) => {
          log::warn!("could not read {}: {failure}", package.package);
          continue;
        }
      };
      let signers = app.maker().map(|maker| maker.signers);
      if app.label != package.label || signers != package.signers || app.abis != package.abis {
        let name = &package.package;
        let (known, label, abis) = (package.clone(), app.label.clone(), app.abis.clone());
        let described = self
          .save(move |library| {
            library.describe(
              &known.package,
              known.build(),
              &label,
              signers.as_deref(),
              abis.as_deref(),
            )
          })
          .await;
        if let Err(failure) = described {
          log::warn!("could not save what {name} is: {failure}");
        }
        self.tell_all(name);
      }
      if let Some(png) = app.icon() {
        self.set_icon(&package.package, package.build(), &png);
      }
    }
  }

  /// Remove the builds that nothing needs. A running app keeps its files, so
  /// this also runs when an app ends. It needs the lock of an add: the files of
  /// a new build are there before the list names them.
  pub(super) async fn discard_old_builds(
    self: &Arc<Self>,
    package: &str,
    _adding: &MutexGuard<'_, ()>,
  ) {
    let Some(known) = self.library.package(package) else {
      return;
    };
    let is_open = known
      .copies
      .iter()
      .any(|entry| self.live.state(&entry.id) != AppState::Stopped);
    if is_open {
      return;
    }
    self
      .discard_builds(&known.package, Some(known.build()))
      .await;
  }

  /// Remove the files of builds, and what BareAPK made out of them. What stays
  /// costs only space.
  async fn discard_builds(self: &Arc<Self>, package: &str, keep: Option<Build>) {
    let (engine, name) = (self.clone(), package.to_string());
    let discard = move || {
      engine.preparer.leave(&name, keep);
      engine.folders.discard_builds(&name, keep)
    };
    let gone = match blocking(discard).await {
      Ok(Ok(gone)) => gone,
      Err(error) | Ok(Err(error)) => {
        log::warn!("could not remove old files of {package}: {error}");
        return;
      }
    };
    if gone.is_empty() || self.programs.find().is_none() {
      return;
    }
    let Ok(driver) = self.driver().await else {
      return;
    };
    for apk in gone {
      if let Err(error) = calls::forget(&driver, &apk).await {
        log::warn!("bareapk keeps what it made of {package}: {error}");
      }
    }
  }

  /// Close an app and delete its data. The app goes with its last entry.
  pub async fn remove(self: &Arc<Self>, id: &str) -> Result<(), Failure> {
    let engine = self.clone();
    let id = id.to_string();
    tauri::async_runtime::spawn(async move { engine.remove_now(&id).await })
      .await
      .map_err(|error| Failure::other("The app was not removed.").detail(error.to_string()))?
  }

  async fn remove_now(self: &Arc<Self>, id: &str) -> Result<(), Failure> {
    self.close(id).await?;
    if self.live.state(id) != AppState::Stopped {
      return Err(Failure::other(
        "The app is still closing. Try again in a moment.",
      ));
    }
    let _no_add = self.adding.lock().await;
    let entry = id.to_string();
    let found = self
      .save(move |library| library.begin_removal(&entry))
      .await?;
    let package = found.package.package;
    if let Err(failure) = self.discard_data(&package, id).await {
      let entry = id.to_string();
      if let Err(error) = self
        .save(move |library| library.cancel_removal(&entry))
        .await
      {
        log::warn!("a removal that did not work stays in the list: {error}");
      }
      return Err(failure);
    }
    let entry = id.to_string();
    self.save(move |library| library.remove(&entry)).await?;
    self.forget_size(id);
    if self.library.package(&package).is_none() {
      self.forget_icon(&package);
      self.discard_builds(&package, None).await;
    }
    if let Some(host) = self.host() {
      host.tell(Change::Removed(id.to_string()));
    }
    self.library.is_removed(id);
    Ok(())
  }

  async fn discard_data(&self, package: &str, id: &str) -> Result<(), Failure> {
    let (folders, package, id) = (self.folders.clone(), package.to_string(), id.to_string());
    blocking(move || folders.discard_data(&package, &id)).await?
  }

  /// Finish the removals that a quit or a crash cut off.
  pub(super) async fn finish_removals(self: &Arc<Self>) {
    let _no_add = self.adding.lock().await;
    for removing in self.library.removing() {
      let mut gone = self.discard_data(&removing.package, &removing.id).await;
      if gone.is_ok() {
        let entry = removing.id.clone();
        gone = self.save(move |library| library.remove(&entry)).await;
      }
      if let Err(failure) = gone {
        log::warn!("a removed app still has data: {failure}");
        continue;
      }
      self.library.is_removed(&removing.id);
      if self.library.package(&removing.package).is_none() {
        self.discard_builds(&removing.package, None).await;
      }
      if let Some(host) = self.host() {
        host.tell(Change::Removed(removing.id));
      }
    }
  }
}
