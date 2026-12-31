//! Add an app, give it a second entry, and remove an entry.

use super::apk::{self, Facts, file_name};
use super::calls;
use super::engine::{Engine, blocking};
use super::files::new_entry_id;
use super::host::Change;
use super::library::{Entry, Package};
use super::model::{Added, App, AppState, Failure, FailureKind, Options, Outcome};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

/// The browser of an app with web pages ends a little later than the app, and
/// can write its data once more. So a removal looks again after these times.
const LOOK_AGAIN: [Duration; 3] = [
  Duration::from_secs(1),
  Duration::from_secs(4),
  Duration::from_secs(15),
];

impl Engine {
  /// Add an app from its files. A newer version updates every entry.
  pub async fn add(self: &Arc<Self>, paths: Vec<PathBuf>) -> Result<Added, Failure> {
    // The caller can go away. A copy that has begun is finished.
    let engine = self.clone();
    tauri::async_runtime::spawn(async move { engine.take_in(paths).await })
      .await
      .map_err(|error| Failure::other("The app was not added.").detail(error.to_string()))?
  }

  pub(super) async fn take_in(self: &Arc<Self>, files: Vec<PathBuf>) -> Result<Added, Failure> {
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
    let _one_at_a_time = self.adding.lock().await;
    let known = self.library.package(&facts.package);
    if let Some(known) = &known {
      let has_files = self
        .folders
        .files(&known.package, known.version_code, &known.files)
        .is_ok();
      if facts.version_code < known.version_code {
        return Err(Failure::other(format!(
          "{} {} is older than version {}, which you have. Remove the app first to go back.",
          known.label, facts.version, known.version
        )));
      }
      if facts.version_code == known.version_code && has_files {
        return self.added(&facts.package, Outcome::Exists);
      }
      self.check_maker(known, &facts).await?;
    }

    let (package, version_code) = (facts.package.clone(), facts.version_code);
    let names = {
      let (folders, package) = (self.folders.clone(), package.clone());
      blocking(move || folders.store(&package, version_code, &files)).await??
    };
    let is_new = known.is_none();
    let next = Package {
      package: facts.package,
      label: facts.label,
      version: facts.version,
      version_code,
      files: names,
      signers: facts.maker.map(|maker| maker.signers),
      prepared: false,
      copies: if is_new {
        vec![Entry::new(new_entry_id(), Options::default())]
      } else {
        Vec::new()
      },
    };
    if let Err(failure) = self.save(move |library| library.put(next)).await {
      let keep = known.map(|known| known.version_code);
      self.discard_versions(&package, keep).await;
      return Err(failure);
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
      Some(png) => self.set_icon(&package, version_code, &png),
      None => self.tell_all(&package),
    }
    if !is_new {
      self.discard_old_versions(&package).await;
    }
    self.added(
      &package,
      if is_new {
        Outcome::Added
      } else {
        Outcome::Updated
      },
    )
  }

  fn added(&self, package: &str, outcome: Outcome) -> Result<Added, Failure> {
    let first = self
      .library
      .package(package)
      .and_then(|package| package.copies.into_iter().next())
      .ok_or_else(Failure::unknown_app)?;
    Ok(Added {
      app: self.app(&first.id)?,
      outcome,
    })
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
      .files(&known.package, known.version_code, &known.files)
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

  /// Get the name and the picture of apps that were added before setup.
  pub(super) async fn fill_in(self: &Arc<Self>) {
    for package in self.library.packages() {
      if self.has_icon(&package.package, package.version_code) {
        continue;
      }
      let Ok(files) = self
        .folders
        .files(&package.package, package.version_code, &package.files)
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
      if app.label != package.label || signers != package.signers {
        let name = &package.package;
        let (known, label) = (package.clone(), app.label.clone());
        let described = self
          .save(move |library| {
            library.describe(
              &known.package,
              known.version_code,
              &label,
              signers.as_deref(),
            )
          })
          .await;
        if let Err(failure) = described {
          log::warn!("could not save what {name} is: {failure}");
        }
        self.tell_all(name);
      }
      if let Some(png) = app.icon() {
        self.set_icon(&package.package, package.version_code, &png);
      }
    }
  }

  /// Remove the versions that nothing needs. A running app keeps its files,
  /// so this also runs when an app ends.
  pub(super) async fn discard_old_versions(&self, package: &str) {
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
      .discard_versions(&known.package, Some(known.version_code))
      .await;
  }

  /// Remove the files of versions, and what BareAPK made out of them. What
  /// stays costs only space.
  async fn discard_versions(&self, package: &str, keep: Option<i64>) {
    let (folders, name) = (self.folders.clone(), package.to_string());
    let gone = match blocking(move || folders.discard_versions(&name, keep)).await {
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

  /// A second entry of the same app, with data of its own.
  pub async fn duplicate(&self, id: &str) -> Result<App, Failure> {
    let id = id.to_string();
    let found = self
      .save(move |library| library.duplicate(&id, new_entry_id()))
      .await?;
    self.tell(&found.entry.id);
    Ok(self.view(&found))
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
      self.discard_versions(&package, None).await;
    }
    if let Some(host) = self.host() {
      host.tell(Change::Removed(id.to_string()));
    }
    let (engine, id) = (self.clone(), id.to_string());
    tauri::async_runtime::spawn(async move {
      for wait in LOOK_AGAIN {
        tokio::time::sleep(wait).await;
        if let Err(error) = engine.discard_data(&package, &id).await {
          log::warn!("could not remove the last data of an app: {error}");
          return;
        }
      }
      engine.library.is_removed(&id);
    });
    Ok(())
  }

  async fn discard_data(&self, package: &str, id: &str) -> Result<(), Failure> {
    let (folders, package, id) = (self.folders.clone(), package.to_string(), id.to_string());
    blocking(move || folders.discard_data(&package, &id)).await?
  }

  /// Finish the removals that a quit or a crash cut off.
  pub(super) async fn finish_removals(&self) {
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
        self.discard_versions(&removing.package, None).await;
      }
      if let Some(host) = self.host() {
        host.tell(Change::Removed(removing.id));
      }
    }
  }
}
