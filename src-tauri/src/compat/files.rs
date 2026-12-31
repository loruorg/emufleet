//! The folders of the apps, and the only place that deletes one.
//!
//! ```text
//! <data root>/compat/library.json
//! <data root>/compat/apps/<package>/<version code>/base.apk, split-1.apk, icon.png
//! <data root>/compat/profiles/<package>/<entry id>/   the data, made by BareAPK
//! <data root>/compat/trash/                           on its way out
//! ```
//!
//! A folder that goes is first renamed into `trash`. The rename is one step,
//! so a deletion that is cut off never leaves half of an app's data behind.

use super::apk;
use super::model::Failure;
use crate::sdk::installer::{format_bytes, free_space_bytes};
use crate::sdk::unpack::{swap_into_place, sweep_dir, unique_sibling};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;

const ICON: &str = "icon.png";
const BASE: &str = "base";
const ENTRY_ID_CHARS: usize = 12;
/// Kept from the name of a file, because an install on an emulator goes by it.
const KINDS: [&str; 5] = ["apk", "apks", "xapk", "apkm", "zip"];
/// Left free on the disk after a copy.
const SPARE_BYTES: u64 = 100 * 1024 * 1024;
/// Windows keeps a file locked for a moment after its program has ended.
const MOVE_TRIES: u32 = 20;
const MOVE_PAUSE: Duration = Duration::from_millis(150);

#[derive(Debug, Clone)]
pub struct Folders {
  root: PathBuf,
}

/// True for a name that Android accepts, which is also a safe folder name.
pub fn is_package_name(name: &str) -> bool {
  let is_part = |part: &str| {
    part.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
      && part.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
  };
  name.len() <= 223 && name.contains('.') && name.split('.').all(is_part)
}

/// A name for the data of a new entry. Short, because Windows limits the
/// length of a path, and the data of an app has deep folders.
pub fn new_entry_id() -> String {
  let id = uuid::Uuid::new_v4().simple().to_string();
  id[..ENTRY_ID_CHARS].to_string()
}

fn is_entry_id(id: &str) -> bool {
  id.len() == ENTRY_ID_CHARS && id.chars().all(|c| c.is_ascii_hexdigit())
}

impl Folders {
  pub fn new(root: PathBuf) -> Self {
    Self { root }
  }

  /// Also the data folder of BareAPK.
  pub fn root(&self) -> &Path {
    &self.root
  }

  fn apps(&self, package: &str) -> PathBuf {
    self.root.join("apps").join(package)
  }

  pub fn version(&self, package: &str, version_code: i64) -> PathBuf {
    self.apps(package).join(version_code.to_string())
  }

  fn profile(&self, package: &str, id: &str) -> PathBuf {
    self.root.join("profiles").join(package).join(id)
  }

  fn trash(&self) -> PathBuf {
    self.root.join("trash")
  }

  /// Copy the files of an app to their folder. Answers their names there.
  /// The folder appears whole or not at all.
  pub fn store(
    &self,
    package: &str,
    version_code: i64,
    files: &[PathBuf],
  ) -> Result<Vec<String>, Failure> {
    if !is_package_name(package) {
      return Err(Failure::other(format!(
        "{package:?} is not a valid name for an Android app."
      )));
    }
    let target = self.version(package, version_code);
    let mut size = 0;
    for file in files {
      let meta = fs::metadata(file).map_err(|error| Failure::io("read the app", file, &error))?;
      size += meta.len();
    }
    fs::create_dir_all(&self.root)
      .map_err(|error| Failure::io("make a folder for the app", &self.root, &error))?;
    if let Some(free) = free_space_bytes(&self.root)
      && free < size + SPARE_BYTES
    {
      return Err(Failure::disk_full().detail(format!(
        "{} are free, and the app has {}",
        format_bytes(free),
        format_bytes(size)
      )));
    }
    let staging = unique_sibling(&target, "staging");
    let copied = copy_all(files, &staging).and_then(|names| {
      swap_into_place(&staging, &target)
        .map_err(|error| Failure::other("Could not save the app.").detail(error))?;
      Ok(names)
    });
    if copied.is_err() {
      let _ = fs::remove_dir_all(&staging);
      // Only when nothing else is in it.
      let _ = fs::remove_dir(self.apps(package));
    }
    copied
  }

  /// The files of a version, or a failure when one is gone.
  pub fn files(
    &self,
    package: &str,
    version_code: i64,
    names: &[String],
  ) -> Result<Vec<PathBuf>, Failure> {
    let folder = self.version(package, version_code);
    let files: Vec<PathBuf> = names.iter().map(|name| folder.join(name)).collect();
    if files.is_empty() || !files.iter().all(|file| file.is_file()) {
      return Err(Failure::not_found(
        "The files of this app are gone. Add the app again. Its data is still there.",
      ));
    }
    Ok(files)
  }

  pub fn icon(&self, package: &str, version_code: i64) -> Option<Vec<u8>> {
    fs::read(self.version(package, version_code).join(ICON)).ok()
  }

  pub fn save_icon(&self, package: &str, version_code: i64, png: &[u8]) -> io::Result<()> {
    fs::write(self.version(package, version_code).join(ICON), png)
  }

  /// Bytes of the files of a version and of the data of an entry.
  pub fn size(&self, package: &str, version_code: i64, id: &str) -> u64 {
    folder_size(&self.version(package, version_code)) + folder_size(&self.profile(package, id))
  }

  /// Delete the data of an entry. It is gone for good when this answers.
  pub fn discard_data(&self, package: &str, id: &str) -> Result<(), Failure> {
    if !is_package_name(package) || !is_entry_id(id) {
      return Err(Failure::other(
        "This entry has a name that cannot be a folder.",
      ));
    }
    self.discard(&self.profile(package, id))?;
    let _ = fs::remove_dir(self.root.join("profiles").join(package));
    Ok(())
  }

  /// Delete the files of an app, all versions or all but one. Answers the
  /// base APK of each version that is gone.
  pub fn discard_versions(
    &self,
    package: &str,
    keep: Option<i64>,
  ) -> Result<Vec<PathBuf>, Failure> {
    if !is_package_name(package) {
      return Err(Failure::other(
        "This app has a name that cannot be a folder.",
      ));
    }
    let folder = self.apps(package);
    let entries = fs::read_dir(&folder).into_iter().flatten().flatten();
    let mut gone = Vec::new();
    for version in entries {
      let code = version.file_name().to_string_lossy().parse::<i64>();
      if code.is_err() || code.ok() == keep {
        continue;
      }
      let version = version.path();
      let files = fs::read_dir(&version).into_iter().flatten().flatten();
      let base = files
        .map(|file| file.path())
        .find(|file| file.file_stem().is_some_and(|stem| stem == BASE));
      self.discard(&version)?;
      gone.extend(base);
    }
    if keep.is_none() {
      self.discard(&folder)?;
    }
    Ok(gone)
  }

  /// Delete the copies that an app made of another one, to hand it over. Only
  /// files in the data of an app go.
  pub fn discard_handover(&self, files: &[PathBuf]) {
    let profiles = self.root.join("profiles");
    let is_ours = |file: &Path| {
      file.starts_with(&profiles)
        && !file
          .components()
          .any(|part| matches!(part, std::path::Component::ParentDir))
    };
    for file in files.iter().filter(|file| is_ours(file)) {
      if let Err(error) = fs::remove_file(file) {
        log::warn!("could not remove {}: {error}", file.display());
      }
    }
  }

  /// Move a folder to the trash and empty the trash. Only a folder inside
  /// `apps` or `profiles` goes, and a link is not followed.
  fn discard(&self, folder: &Path) -> Result<(), Failure> {
    let is_ours = ["apps", "profiles"].iter().any(|area| {
      folder.strip_prefix(self.root.join(area)).is_ok_and(|rest| {
        let mut parts = rest.components();
        parts.clone().next().is_some()
          && parts.all(|part| matches!(part, std::path::Component::Normal(_)))
      })
    });
    if !is_ours {
      return Err(Failure::other(format!(
        "{} is not a folder of an app, so it stays.",
        folder.display()
      )));
    }
    match fs::symlink_metadata(folder) {
      Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
      Err(error) => return Err(Failure::io("delete the data of the app", folder, &error)),
      Ok(meta) if !meta.is_dir() => {
        return Err(Failure::other(format!(
          "{} is not a folder, so it stays.",
          folder.display()
        )));
      }
      Ok(_) => {}
    }
    let trash = self.trash();
    fs::create_dir_all(&trash)
      .map_err(|error| Failure::io("delete the data of the app", &trash, &error))?;
    let away = trash.join(uuid::Uuid::new_v4().simple().to_string());
    let mut tries = 0;
    while let Err(error) = fs::rename(folder, &away) {
      tries += 1;
      if tries == MOVE_TRIES {
        return Err(Failure::io("delete the data of the app", folder, &error));
      }
      std::thread::sleep(MOVE_PAUSE);
    }
    // What stays goes at the next start.
    if let Err(error) = fs::remove_dir_all(&away) {
      log::warn!("could not empty {}: {error}", away.display());
    }
    Ok(())
  }

  /// Finish what a crash or a kill cut off: the trash, and copies that were
  /// not complete. Data that no entry has stays: it can be of an entry that a
  /// damaged list has lost.
  pub fn sweep(&self) {
    let trash = self.trash();
    if trash.is_dir()
      && let Err(error) = fs::remove_dir_all(&trash)
    {
      log::warn!("could not empty {}: {error}", trash.display());
    }
    for package in fs::read_dir(self.root.join("apps"))
      .into_iter()
      .flatten()
      .flatten()
    {
      sweep_dir(&package.path());
    }
  }
}

/// An app as its folders show it, for a list that is lost.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Leftover {
  pub package: String,
  pub version_code: i64,
  /// Names in the folder of the version, the base first.
  pub files: Vec<String>,
  /// The entries that have data.
  pub ids: Vec<String>,
}

impl Folders {
  /// The apps that are on the disk, whatever the list says.
  pub fn leftovers(&self) -> Vec<Leftover> {
    names(&self.root.join("apps"))
      .into_iter()
      .filter(|package| is_package_name(package))
      .filter_map(|package| {
        let versions = names(&self.apps(&package)).into_iter();
        let version_code = versions.filter_map(|name| name.parse::<i64>().ok()).max()?;
        let mut files = names(&self.version(&package, version_code));
        files.retain(|name| name != ICON);
        files.sort_by_key(|name| (!name.starts_with(BASE), name.len(), name.clone()));
        let mut ids = names(&self.root.join("profiles").join(&package));
        ids.retain(|id| is_entry_id(id));
        ids.sort();
        files.first().filter(|name| name.starts_with(BASE))?;
        Some(Leftover {
          package,
          version_code,
          files,
          ids,
        })
      })
      .collect()
  }

  /// BareAPK has Android files here, of whatever version.
  pub fn has_android_files(&self) -> bool {
    !names(&self.root.join("platforms")).is_empty()
  }
}

fn names(folder: &Path) -> Vec<String> {
  let entries = fs::read_dir(folder).into_iter().flatten().flatten();
  entries
    .map(|entry| entry.file_name().to_string_lossy().into_owned())
    .collect()
}

fn copy_all(files: &[PathBuf], folder: &Path) -> Result<Vec<String>, Failure> {
  fs::create_dir_all(folder)
    .map_err(|error| Failure::io("make a folder for the app", folder, &error))?;
  let mut names = Vec::with_capacity(files.len());
  for (index, file) in files.iter().enumerate() {
    let kind = file
      .extension()
      .map(|kind| kind.to_string_lossy().to_ascii_lowercase())
      .filter(|kind| KINDS.contains(&kind.as_str()))
      .unwrap_or_else(|| "apk".to_string());
    let name = match index {
      0 => format!("{BASE}.{kind}"),
      _ => format!("split-{index}.{kind}"),
    };
    fs::copy(file, folder.join(&name))
      .map_err(|error| Failure::io(&format!("copy {}", apk::file_name(file)), file, &error))?;
    names.push(name);
  }
  Ok(names)
}

/// Bytes of all files below a folder. Links are not followed.
pub fn folder_size(folder: &Path) -> u64 {
  let entries = fs::read_dir(folder).into_iter().flatten().flatten();
  entries
    .map(|entry| match entry.file_type() {
      Ok(kind) if kind.is_dir() => folder_size(&entry.path()),
      Ok(kind) if kind.is_file() => entry.metadata().map_or(0, |meta| meta.len()),
      _ => 0,
    })
    .sum()
}

#[cfg(test)]
mod tests {
  use super::*;

  const X: &str = "0123456789ab";
  const Y: &str = "fedcba987654";

  fn folders() -> (tempfile::TempDir, Folders) {
    let root = tempfile::tempdir().expect("root");
    let folders = Folders::new(root.path().join("compat"));
    (root, folders)
  }

  #[test]
  fn an_app_is_copied_whole_and_replaced_whole() {
    let (root, folders) = folders();
    let (a, b) = (root.path().join("a.apk"), root.path().join("b.apk"));
    fs::write(&a, "one").expect("write");
    fs::write(&b, "two").expect("write");
    let names = folders.store("org.a", 7, &[a.clone(), b]).expect("store");
    assert_eq!(names, ["base.apk", "split-1.apk"]);
    let files = folders.files("org.a", 7, &names).expect("files");
    assert_eq!(fs::read_to_string(&files[1]).expect("read"), "two");
    assert_eq!(folders.size("org.a", 7, X), 6);

    let names = folders.store("org.a", 7, &[a]).expect("again");
    assert_eq!(names, ["base.apk"]);
    assert!(!files[1].exists());
    fs::remove_file(&files[0]).expect("remove");
    assert!(folders.files("org.a", 7, &names).is_err());
  }

  #[test]
  fn a_copy_that_fails_leaves_nothing() {
    let (root, folders) = folders();
    let missing = root.path().join("gone.apk");
    assert!(folders.store("org.a", 1, &[missing]).is_err());
    // A folder can be measured but not copied.
    assert!(
      folders
        .store("org.a", 1, &[root.path().to_path_buf()])
        .is_err()
    );
    assert!(!folders.apps("org.a").exists());
  }

  #[test]
  fn only_folders_of_apps_are_deleted() {
    let (root, folders) = folders();
    let keep = root.path().join("keep");
    fs::create_dir_all(&keep).expect("keep");
    assert!(folders.discard(&keep).is_err());
    assert!(folders.discard(folders.root()).is_err());
    assert!(folders.discard(&folders.root().join("apps")).is_err());
    let out = folders
      .root()
      .join("apps")
      .join("..")
      .join("..")
      .join("keep");
    assert!(folders.discard(&out).is_err());
    for id in ["", "..", "a/b", ".", "0123456789a/"] {
      assert!(folders.discard_data("org.a", id).is_err(), "{id:?}");
    }
    assert!(folders.discard_data("..", X).is_err());
    assert!(keep.exists());
  }

  #[test]
  fn data_and_old_versions_go_and_the_rest_stays() {
    let (_root, folders) = folders();
    for id in [X, Y] {
      fs::create_dir_all(folders.profile("org.a", id).join("data")).expect("profile");
    }
    for code in [1, 2, 3] {
      fs::create_dir_all(folders.version("org.a", code)).expect("version");
    }
    folders.discard_data("org.a", X).expect("data");
    assert!(!folders.profile("org.a", X).exists());
    assert!(folders.profile("org.a", Y).exists());
    folders.discard_data("org.a", X).expect("twice is fine");

    fs::write(folders.version("org.a", 1).join("base.apks"), "x").expect("base");
    let gone = folders.discard_versions("org.a", Some(2)).expect("old");
    assert_eq!(gone, [folders.version("org.a", 1).join("base.apks")]);
    assert!(folders.version("org.a", 2).exists());
    assert!(!folders.version("org.a", 1).exists() && !folders.version("org.a", 3).exists());
    folders.discard_versions("org.a", None).expect("all");
    assert!(!folders.apps("org.a").exists());
  }

  #[test]
  fn a_cleanup_leaves_data_and_the_folders_show_the_apps() {
    let (root, folders) = folders();
    let file = root.path().join("a.apk");
    fs::write(&file, "x").expect("write");
    let names = folders
      .store("org.a", 7, &[file.clone(), file.clone()])
      .expect("store");
    folders.store("org.a", 3, &[file]).expect("older");
    folders.save_icon("org.a", 7, b"png").expect("icon");
    for id in [Y, X, "default"] {
      fs::create_dir_all(folders.profile("org.a", id)).expect("profile");
    }
    fs::create_dir_all(folders.root().join("apps").join("0123456789abcdef")).expect("made");
    folders.sweep();
    assert_eq!(
      folders.leftovers(),
      [Leftover {
        package: "org.a".into(),
        version_code: 7,
        files: names,
        ids: vec![X.into(), Y.into()],
      }]
    );
    assert!(!folders.has_android_files());
    fs::create_dir_all(folders.root().join("platforms").join("android-34")).expect("platform");
    assert!(folders.has_android_files());
  }

  #[cfg(unix)]
  #[test]
  fn a_link_is_never_followed() {
    let (root, folders) = folders();
    let keep = root.path().join("keep");
    fs::create_dir_all(&keep).expect("keep");
    fs::write(keep.join("file"), "x").expect("write");
    let link = folders.profile("org.a", X);
    fs::create_dir_all(link.parent().expect("parent")).expect("parent");
    std::os::unix::fs::symlink(&keep, &link).expect("link");
    assert!(folders.discard_data("org.a", X).is_err());
    assert!(keep.join("file").exists());
  }

  #[test]
  fn package_names_are_safe_folder_names() {
    for good in ["org.a", "com.Example.app_2", "_x.y"] {
      assert!(is_package_name(good), "{good}");
    }
    for bad in ["", "a", "..", "a..b", "a.b/c", "a.1b", "a.b c", "a.\u{e9}"] {
      assert!(!is_package_name(bad), "{bad}");
    }
  }
}
