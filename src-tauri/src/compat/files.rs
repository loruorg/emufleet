//! The folders of the apps, and the only place that deletes one.
//!
//! ```text
//! <data root>/compat/library.json
//! <data root>/compat/apps/<package>/<build>/base.apk, split-1.apk, icon.png
//! <data root>/compat/profiles/<package>/<entry id>/   the data, made by BareAPK
//! <data root>/compat/trash/                           on its way out
//! ```
//!
//! A build is the version code, and `7-1`, `7-2` for further builds of version
//! 7. The files of a build never change: an app that is open reads them, and
//! Windows would not let them go. So new files always get a new folder.
//!
//! A folder that goes is first renamed into `trash`. The rename is one step,
//! so a deletion that is cut off never leaves half of an app's data behind.

use super::apk;
use super::model::Failure;
use crate::sdk::installer::{format_bytes, free_space_bytes};
use crate::sdk::unpack::{swap_into_place, sweep_dir, unique_sibling};
use std::fs;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::time::Duration;

const ICON: &str = "icon.png";
const BASE: &str = "base";
const ENTRY_ID_CHARS: usize = 12;
/// Kept from the name of a file, because an install on an emulator goes by it.
const KINDS: [&str; 5] = ["apk", "apks", "xapk", "apkm", "zip"];
/// How much of two files is compared at a time.
const COMPARED_BYTES: usize = 256 * 1024;
/// Left free on the disk after a copy.
const SPARE_BYTES: u64 = 100 * 1024 * 1024;
/// Windows keeps a file locked for a moment after its program has ended.
const MOVE_TRIES: u32 = 20;
const MOVE_PAUSE: Duration = Duration::from_millis(150);

/// One build of a version. A developer makes many builds with one version
/// code, and each further one gets a number of its own.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Build {
  pub version_code: i64,
  /// 0 for the first.
  pub number: u32,
}

impl std::fmt::Display for Build {
  /// The name of its folder.
  fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    match self.number {
      0 => write!(f, "{}", self.version_code),
      number => write!(f, "{}-{number}", self.version_code),
    }
  }
}

impl Build {
  fn parse(name: &str) -> Option<Self> {
    if let Ok(version_code) = name.parse() {
      return Some(Self {
        version_code,
        number: 0,
      });
    }
    let (version_code, number) = name.rsplit_once('-')?;
    let build = Self {
      version_code: version_code.parse().ok()?,
      number: number.parse().ok()?,
    };
    // Only a name that EmuFleet would give, so no other folder counts.
    (build.to_string() == name).then_some(build)
  }
}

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

  fn build(&self, package: &str, build: Build) -> PathBuf {
    self.apps(package).join(build.to_string())
  }

  /// A build of this version that has no folder.
  fn free_build(&self, package: &str, version_code: i64) -> Build {
    let taken = names(&self.apps(package))
      .iter()
      .filter_map(|name| Build::parse(name))
      .filter(|build| build.version_code == version_code)
      .map(|build| build.number)
      .max();
    Build {
      version_code,
      number: taken.map_or(0, |number| number + 1),
    }
  }

  fn profile(&self, package: &str, id: &str) -> PathBuf {
    self.root.join("profiles").join(package).join(id)
  }

  fn trash(&self) -> PathBuf {
    self.root.join("trash")
  }

  /// Copy the files of an app to a folder of their own. Answers which build
  /// they are now, and their names there. The folder appears whole or not at
  /// all, and those of other builds stay as they are.
  pub fn store(
    &self,
    package: &str,
    version_code: i64,
    files: &[PathBuf],
  ) -> Result<(Build, Vec<String>), Failure> {
    if !is_package_name(package) {
      return Err(Failure::other(format!(
        "{package:?} is not a valid name for an Android app."
      )));
    }
    let build = self.free_build(package, version_code);
    let target = self.build(package, build);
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
      Ok((build, names))
    });
    if copied.is_err() {
      let _ = fs::remove_dir_all(&staging);
      // Only when nothing else is in it.
      let _ = fs::remove_dir(self.apps(package));
    }
    copied
  }

  /// The files of a build, or a failure when one is gone.
  pub fn files(
    &self,
    package: &str,
    build: Build,
    names: &[String],
  ) -> Result<Vec<PathBuf>, Failure> {
    let folder = self.build(package, build);
    let files: Vec<PathBuf> = names.iter().map(|name| folder.join(name)).collect();
    if files.is_empty() || !files.iter().all(|file| file.is_file()) {
      return Err(Failure::not_found(
        "The files of this app are gone. Add the app again. Its data is still there.",
      ));
    }
    Ok(files)
  }

  pub fn icon(&self, package: &str, build: Build) -> Option<Vec<u8>> {
    fs::read(self.build(package, build).join(ICON)).ok()
  }

  pub fn save_icon(&self, package: &str, build: Build, png: &[u8]) -> io::Result<()> {
    fs::write(self.build(package, build).join(ICON), png)
  }

  /// Bytes of the files of a build and of the data of an entry.
  pub fn size(&self, package: &str, build: Build, id: &str) -> u64 {
    folder_size(&self.build(package, build)) + folder_size(&self.profile(package, id))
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

  /// Delete the files of one build.
  pub fn discard_build(&self, package: &str, build: Build) -> Result<(), Failure> {
    self.discard(&self.build(package, build))?;
    // Only when nothing else is in it.
    let _ = fs::remove_dir(self.apps(package));
    Ok(())
  }

  /// Delete the files of an app, all builds or all but one. Answers the base
  /// APK of each build that is gone.
  pub fn discard_builds(
    &self,
    package: &str,
    keep: Option<Build>,
  ) -> Result<Vec<PathBuf>, Failure> {
    if !is_package_name(package) {
      return Err(Failure::other(
        "This app has a name that cannot be a folder.",
      ));
    }
    let folder = self.apps(package);
    let entries = fs::read_dir(&folder).into_iter().flatten().flatten();
    let mut gone = Vec::new();
    for entry in entries {
      let build = Build::parse(&entry.file_name().to_string_lossy());
      if build.is_none() || build == keep {
        continue;
      }
      let build = entry.path();
      let files = fs::read_dir(&build).into_iter().flatten().flatten();
      let base = files
        .map(|file| file.path())
        .find(|file| file.file_stem().is_some_and(|stem| stem == BASE));
      self.discard(&build)?;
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
  pub build: Build,
  /// Names in the folder of the build, the base first.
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
        let builds = names(&self.apps(&package));
        let build = builds.iter().filter_map(|name| Build::parse(name)).max()?;
        let mut files = names(&self.build(&package, build));
        files.retain(|name| name != ICON);
        files.sort_by_key(|name| (!name.starts_with(BASE), name.len(), name.clone()));
        let mut ids = names(&self.root.join("profiles").join(&package));
        ids.retain(|id| is_entry_id(id));
        ids.sort();
        files.first().filter(|name| name.starts_with(BASE))?;
        Some(Leftover {
          package,
          build,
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

/// True when each of `files` is among `known`, byte for byte.
pub fn are_all_among(files: &[PathBuf], known: &[PathBuf]) -> bool {
  files.iter().all(|file| {
    let mut known = known.iter();
    known.any(|known| is_same(file, known).unwrap_or(false))
  })
}

fn is_same(a: &Path, b: &Path) -> io::Result<bool> {
  let (mut a, mut b) = (fs::File::open(a)?, fs::File::open(b)?);
  let mut left = a.metadata()?.len();
  if left != b.metadata()?.len() {
    return Ok(false);
  }
  let (mut of_a, mut of_b) = (vec![0; COMPARED_BYTES], vec![0; COMPARED_BYTES]);
  while left > 0 {
    let part = COMPARED_BYTES.min(usize::try_from(left).unwrap_or(COMPARED_BYTES));
    a.read_exact(&mut of_a[..part])?;
    b.read_exact(&mut of_b[..part])?;
    if of_a[..part] != of_b[..part] {
      return Ok(false);
    }
    left -= part as u64;
  }
  Ok(true)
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

  fn first(version_code: i64) -> Build {
    Build {
      version_code,
      number: 0,
    }
  }

  #[test]
  fn an_app_is_copied_whole_and_a_new_build_leaves_the_old_one_alone() {
    let (root, folders) = folders();
    let (a, b) = (root.path().join("a.apk"), root.path().join("b.apk"));
    fs::write(&a, "one").expect("write");
    fs::write(&b, "two").expect("write");
    let (build, names) = folders
      .store("org.a", 7, &[a.clone(), b.clone()])
      .expect("store");
    assert_eq!((build, build.to_string().as_str()), (first(7), "7"));
    assert_eq!(names, ["base.apk", "split-1.apk"]);
    let files = folders.files("org.a", build, &names).expect("files");
    assert_eq!(fs::read_to_string(&files[1]).expect("read"), "two");
    assert_eq!(folders.size("org.a", build, X), 6);

    let (next, names) = folders
      .store("org.a", 7, std::slice::from_ref(&b))
      .expect("again");
    assert!(next > build);
    assert_eq!(next.to_string(), "7-1");
    let new = folders.files("org.a", next, &names).expect("files");
    assert_eq!(fs::read_to_string(&new[0]).expect("read"), "two");
    assert_eq!(fs::read_to_string(&files[0]).expect("read"), "one");

    // A number that is in use never comes again, also when a lower one is free.
    let gone = folders.discard_builds("org.a", Some(next)).expect("old");
    assert_eq!(gone, [files[0].clone()]);
    let (third, _) = folders.store("org.a", 7, &[a]).expect("third");
    assert_eq!(third.to_string(), "7-2");
    fs::remove_file(&new[0]).expect("remove");
    assert!(folders.files("org.a", next, &names).is_err());
  }

  #[test]
  fn only_names_of_builds_are_builds() {
    for name in ["0", "7", "7-1", "-3", "-3-12"] {
      let build = Build::parse(name).unwrap_or_else(|| panic!("{name}"));
      assert_eq!(build.to_string(), name);
    }
    for name in ["", "7-0", "7-01", "7-x", "x", "7-1-", ".7.staging-1-2"] {
      assert_eq!(Build::parse(name), None, "{name}");
    }
    let build = |name| Build::parse(name).expect("build");
    assert!(build("7-2") < build("7-10") && build("7-10") < build("8"));
  }

  #[test]
  fn files_are_the_same_only_byte_for_byte() {
    let root = tempfile::tempdir().expect("root");
    let file = |name: &str, bytes: &[u8]| {
      let path = root.path().join(name);
      fs::write(&path, bytes).expect("write");
      path
    };
    let mut large = vec![7; COMPARED_BYTES + 10];
    let base = file("base", &large);
    let copy = file("copy", &large);
    large[COMPARED_BYTES + 5] = 8;
    let other = file("other", &large);
    let split = file("split", b"split");
    let empty = file("empty", b"");
    let known = [base, split.clone()];
    assert!(are_all_among(&[copy.clone(), split.clone()], &known));
    // The order says nothing, and neither does a part that was left out.
    assert!(are_all_among(&[split.clone(), copy.clone()], &known));
    assert!(are_all_among(std::slice::from_ref(&copy), &known));
    assert!(!are_all_among(&[copy, other], &known));
    assert!(!are_all_among(&[empty], &known));
    assert!(!are_all_among(&[root.path().join("gone")], &known));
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
      fs::create_dir_all(folders.build("org.a", first(code))).expect("version");
    }
    folders.discard_data("org.a", X).expect("data");
    assert!(!folders.profile("org.a", X).exists());
    assert!(folders.profile("org.a", Y).exists());
    folders.discard_data("org.a", X).expect("twice is fine");

    fs::write(folders.build("org.a", first(1)).join("base.apks"), "x").expect("base");
    let gone = folders
      .discard_builds("org.a", Some(first(2)))
      .expect("old");
    assert_eq!(gone, [folders.build("org.a", first(1)).join("base.apks")]);
    assert!(folders.build("org.a", first(2)).exists());
    assert!(
      !folders.build("org.a", first(1)).exists() && !folders.build("org.a", first(3)).exists()
    );
    folders.discard_builds("org.a", None).expect("all");
    assert!(!folders.apps("org.a").exists());
  }

  #[test]
  fn a_cleanup_leaves_data_and_the_folders_show_the_apps() {
    let (root, folders) = folders();
    let file = root.path().join("a.apk");
    fs::write(&file, "x").expect("write");
    let (build, names) = folders
      .store("org.a", 7, &[file.clone(), file.clone()])
      .expect("store");
    folders.store("org.a", 3, &[file]).expect("older");
    folders.save_icon("org.a", build, b"png").expect("icon");
    for id in [Y, X, "default"] {
      fs::create_dir_all(folders.profile("org.a", id)).expect("profile");
    }
    fs::create_dir_all(folders.root().join("apps").join("0123456789abcdef")).expect("made");
    folders.sweep();
    assert_eq!(
      folders.leftovers(),
      [Leftover {
        package: "org.a".into(),
        build,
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
