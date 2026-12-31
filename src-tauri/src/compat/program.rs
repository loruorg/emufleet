//! Where the `bareapk` program is, and how EmuFleet gets it.
//!
//! `program.json` pins one release of BareAPK. A `bareapk` of that version
//! beside EmuFleet's own program comes first, for development and for
//! packages that bring it. Else EmuFleet downloads the release, checks its
//! SHA-256 and keeps the program in `<data root>/compat/program/<version>/`.
//! After an update of EmuFleet the version from before runs on until the new
//! one is there.

use super::model::{Failure, FailureKind};
use crate::runtime::proc::{self, user_command};
use crate::sdk::installer::{
  self, CancellationToken, downloaded_bytes, is_cancellation, verify_checksum_async,
};
use crate::sdk::repository::{Archive, ChecksumKind};
use crate::sdk::unpack::{swap_into_place, sweep_dir, unique_sibling};
use serde::Deserialize;
use std::collections::{BTreeMap, HashMap};
use std::fs::{self, File};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock, PoisonError};
use std::time::{Duration, SystemTime};

const RELEASES: &str = "https://github.com/loruorg/bareapk/releases/download";
const NAME: &str = if cfg!(windows) {
  "bareapk.exe"
} else {
  "bareapk"
};
/// What EmuFleet takes from the archive: the program, and the licenses of the
/// code in it.
const WANTED: [&str; 4] = [NAME, "LICENSE", "NOTICE", "THIRD-PARTY.txt"];
/// The oldest GNU C library that the program starts with.
const OLDEST_GLIBC: (u32, u32) = (2, 35);
const VERSION_LIMIT: Duration = Duration::from_secs(15);
const PROGRESS_EVERY: Duration = Duration::from_millis(200);

/// `program.json`: the pinned release.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Pins {
  pub version: String,
  pub android: AndroidFiles,
  pub browser: PinnedBrowser,
  /// The archive for each Rust target. Empty in a build that was made before
  /// the release.
  files: BTreeMap<String, Pin>,
}

/// Bytes of the Android files that this release gets from Google.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
pub struct AndroidFiles {
  pub download: u64,
  pub installed: u64,
}

/// The browser that BareAPK gets for a computer without one, as far as it has
/// to be known before BareAPK is here.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct PinnedBrowser {
  pub download: u64,
  pub terms: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Pin {
  pub sha256: String,
  pub size: u64,
}

pub fn pins() -> &'static Pins {
  static PINS: OnceLock<Pins> = OnceLock::new();
  PINS.get_or_init(|| {
    serde_json::from_str(include_str!("program.json")).expect("program.json is checked by a test")
  })
}

/// The Rust target of this computer, when BareAPK has a release for it.
pub fn target() -> Option<&'static str> {
  Some(match (std::env::consts::OS, std::env::consts::ARCH) {
    ("macos", "aarch64") => "aarch64-apple-darwin",
    ("macos", "x86_64") => "x86_64-apple-darwin",
    ("windows", "x86_64") => "x86_64-pc-windows-msvc",
    ("windows", "aarch64") => "aarch64-pc-windows-msvc",
    ("linux", "x86_64") if cfg!(target_env = "gnu") => "x86_64-unknown-linux-gnu",
    ("linux", "aarch64") if cfg!(target_env = "gnu") => "aarch64-unknown-linux-gnu",
    _ => return None,
  })
}

/// Why no Android app can run on this computer, whatever a person does here.
pub fn obstacle() -> Option<Failure> {
  static OBSTACLE: OnceLock<Option<Failure>> = OnceLock::new();
  OBSTACLE.get_or_init(|| glibc().and_then(too_old)).clone()
}

/// The failure of a computer with this GNU C library, when it is too old.
fn too_old((major, minor): (u32, u32)) -> Option<Failure> {
  if (major, minor) >= OLDEST_GLIBC {
    return None;
  }
  let failure = Failure::new(
    FailureKind::Unsupported,
    "Android apps need a newer Linux here, such as Ubuntu 22.04 or Debian 12.",
  )
  .detail(format!(
    "glibc is {major}.{minor}, and {}.{} is the oldest that works",
    OLDEST_GLIBC.0, OLDEST_GLIBC.1
  ));
  Some(failure)
}

/// The version of the GNU C library. `None` on other systems.
fn glibc() -> Option<(u32, u32)> {
  if !cfg!(all(target_os = "linux", target_env = "gnu")) {
    return None;
  }
  let mut command = user_command("getconf");
  command.arg("GNU_LIBC_VERSION");
  glibc_version(&proc::stdout_of(command, VERSION_LIMIT)?)
}

/// Reads `glibc 2.41`. Pure.
fn glibc_version(text: &str) -> Option<(u32, u32)> {
  let mut parts = text.split_whitespace().last()?.split('.');
  Some((parts.next()?.parse().ok()?, parts.next()?.parse().ok()?))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Program {
  pub path: PathBuf,
  pub version: String,
  /// Options before all others. Only tests have some.
  pub arguments: Vec<String>,
}

#[derive(Debug, Clone)]
pub enum Programs {
  /// The one beside EmuFleet, or a managed copy below this folder.
  Managed(PathBuf),
  /// This one, for tests.
  #[cfg(test)]
  Fixed(Program),
}

impl Programs {
  /// The program to use now.
  pub fn find(&self) -> Option<Program> {
    let folder = match self {
      #[cfg(test)]
      Self::Fixed(program) => return Some(program.clone()),
      Self::Managed(folder) => folder,
    };
    current(folder).or_else(|| {
      // Not the pinned one, but better than none.
      let mut others = versions(folder);
      others.sort_by_key(|(order, _)| order.clone());
      let (_, version) = others.pop()?;
      Some(managed(folder, &version))
    })
  }

  /// The program is the one that this EmuFleet wants.
  pub fn is_current(&self) -> bool {
    match self {
      #[cfg(test)]
      Self::Fixed(_) => true,
      Self::Managed(folder) => current(folder).is_some(),
    }
  }

  /// Remove the versions that an older EmuFleet used, and their downloads.
  /// Only while no program runs.
  pub fn discard_old(&self) {
    if let Self::Managed(folder) = self
      && current(folder).is_some()
    {
      discard_others(folder, &folder.join(&pins().version));
    }
  }

  /// The archive for this computer.
  pub fn pin() -> Option<&'static Pin> {
    pins().files.get(target()?)
  }

  /// Download, check and unpack the pinned release. A download that was cut
  /// off goes on where it stopped.
  pub async fn install(
    &self,
    cancel: &CancellationToken,
    progress: impl Fn(u64, u64),
  ) -> Result<(), Failure> {
    let folder = match self {
      #[cfg(test)]
      Self::Fixed(_) => return Ok(()),
      Self::Managed(folder) => folder,
    };
    let version = &pins().version;
    let (Some(target), Some(pin)) = (target(), Self::pin()) else {
      return Err(Failure::other(
        "This version of EmuFleet does not have the program that runs Android apps. Install the \
         newest EmuFleet.",
      ));
    };
    fs::create_dir_all(folder)
      .map_err(|error| Failure::io("make a folder for the download", folder, &error))?;
    let kind = if cfg!(windows) { "zip" } else { "tar.gz" };
    let name = format!("bareapk-{version}-{target}");
    let archive = Archive {
      url: format!("{RELEASES}/v{version}/{name}.{kind}"),
      size: pin.size,
      checksum: pin.sha256.clone(),
      checksum_type: ChecksumKind::Sha256,
      host_os: None,
      host_arch: None,
    };
    let partial = folder.join(format!("{name}.{kind}.part"));
    download(&archive, &name, &partial, cancel, progress).await?;
    if let Err(error) =
      verify_checksum_async(&partial, ChecksumKind::Sha256, &archive.checksum).await
    {
      let _ = fs::remove_file(&partial);
      return Err(Failure::other("The download was damaged. Try again.").detail(error));
    }
    let installed = folder.join(version);
    tauri::async_runtime::spawn_blocking(move || {
      unpack(&partial, &installed)?;
      let _ = fs::remove_file(&partial);
      Ok(())
    })
    .await
    .map_err(|error| Failure::other("Could not unpack the program.").detail(error.to_string()))?
  }
}

fn managed(folder: &Path, version: &str) -> Program {
  Program {
    path: folder.join(version).join(NAME),
    version: version.to_string(),
    arguments: Vec::new(),
  }
}

/// The pinned version: beside EmuFleet, or managed.
fn current(folder: &Path) -> Option<Program> {
  let pinned = &pins().version;
  let beside = std::env::current_exe()
    .ok()
    .and_then(|exe| Some(exe.parent()?.join(NAME)))
    .filter(|path| path.is_file() && version_of(path).as_ref() == Some(pinned));
  if let Some(path) = beside {
    return Some(Program {
      path,
      version: pinned.clone(),
      arguments: Vec::new(),
    });
  }
  let program = managed(folder, pinned);
  program.path.is_file().then_some(program)
}

/// The versions that are installed, with a value to sort them by.
fn versions(folder: &Path) -> Vec<(Vec<u64>, String)> {
  let entries = fs::read_dir(folder).into_iter().flatten().flatten();
  entries
    .filter(|entry| entry.path().join(NAME).is_file())
    .filter_map(|entry| {
      let name = entry.file_name().into_string().ok()?;
      let order = name
        .split('.')
        .map(|part| part.parse().ok())
        .collect::<Option<_>>()?;
      Some((order, name))
    })
    .collect()
}

/// What a program says that it is. It is asked once for each file.
fn version_of(path: &Path) -> Option<String> {
  type Known = Mutex<HashMap<PathBuf, (Option<SystemTime>, Option<String>)>>;
  static KNOWN: OnceLock<Known> = OnceLock::new();
  let changed = fs::metadata(path).and_then(|meta| meta.modified()).ok();
  let mut known = KNOWN
    .get_or_init(Mutex::default)
    .lock()
    .unwrap_or_else(PoisonError::into_inner);
  if let Some((then, version)) = known.get(path)
    && *then == changed
  {
    return version.clone();
  }
  let mut command = user_command(path);
  command.arg("--version");
  let version = proc::stdout_of(command, VERSION_LIMIT)
    .and_then(|text| text.split_whitespace().last().map(str::to_string));
  if version.as_ref() != Some(&pins().version) {
    log::warn!(
      "{} is version {version:?}, and this EmuFleet needs {}, so it is not used",
      path.display(),
      pins().version
    );
  }
  known.insert(path.to_path_buf(), (changed, version.clone()));
  version
}

async fn download(
  archive: &Archive,
  name: &str,
  partial: &Path,
  cancel: &CancellationToken,
  progress: impl Fn(u64, u64),
) -> Result<(), Failure> {
  let key = [name.to_string()];
  let transfer = installer::download_archive(None, archive, name, partial, cancel);
  tokio::pin!(transfer);
  let result = loop {
    tokio::select! {
      result = &mut transfer => break result,
      () = tokio::time::sleep(PROGRESS_EVERY) => progress(downloaded_bytes(&key), archive.size),
    }
  };
  result.map_err(|error| {
    if is_cancellation(&error) {
      return Failure::cancelled("The download was stopped.");
    }
    if error.contains("os error 28") || error.contains("os error 112") {
      return Failure::disk_full().detail(error);
    }
    Failure::new(
      FailureKind::Network,
      "The download did not work. Check the internet connection and try again.",
    )
    .detail(error)
  })
}

/// Take the wanted files out of the archive, and put them in place together.
fn unpack(archive: &Path, installed: &Path) -> Result<(), Failure> {
  let failed = |error: io::Error| Failure::io("unpack the program", archive, &error);
  if let Some(parent) = installed.parent() {
    sweep_dir(parent);
  }
  let staging = unique_sibling(installed, "staging");
  let result = fs::create_dir_all(&staging)
    .and_then(|()| {
      if archive.to_string_lossy().ends_with(".zip.part") {
        take_from_zip(archive, &staging)
      } else {
        take_from_tar(archive, &staging)
      }
    })
    .map_err(failed)
    .and_then(|()| {
      if !staging.join(NAME).is_file() {
        return Err(Failure::other("The download does not have the program."));
      }
      swap_into_place(&staging, installed)
        .map_err(|error| Failure::other("Could not save the program.").detail(error))
    });
  if staging.exists() {
    let _ = fs::remove_dir_all(&staging);
  }
  result
}

/// The wanted name at the end of a path in an archive: `<folder>/<name>`.
fn wanted(path: &Path) -> Option<&'static str> {
  let mut parts = path.components().rev();
  let leaf = parts.next()?.as_os_str();
  // Not a file of the same name in a deeper folder.
  if parts.count() > 1 {
    return None;
  }
  WANTED.into_iter().find(|name| leaf == *name)
}

fn take_from_tar(archive: &Path, folder: &Path) -> io::Result<()> {
  let mut archive = tar::Archive::new(flate2::read::GzDecoder::new(File::open(archive)?));
  for entry in archive.entries()? {
    let mut entry = entry?;
    let name = wanted(&entry.path()?);
    if let Some(name) = name
      && entry.header().entry_type().is_file()
    {
      write(&mut entry, folder, name)?;
    }
  }
  Ok(())
}

fn take_from_zip(archive: &Path, folder: &Path) -> io::Result<()> {
  let mut archive = zip::ZipArchive::new(File::open(archive)?)?;
  for index in 0..archive.len() {
    let mut entry = archive.by_index(index)?;
    let name = entry.enclosed_name().as_deref().and_then(wanted);
    if let Some(name) = name
      && entry.is_file()
    {
      write(&mut entry, folder, name)?;
    }
  }
  Ok(())
}

fn write(from: &mut impl io::Read, folder: &Path, name: &str) -> io::Result<()> {
  let path = folder.join(name);
  io::copy(from, &mut File::create(&path)?)?;
  #[cfg(unix)]
  if name == NAME {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(&path, fs::Permissions::from_mode(0o755))?;
  }
  Ok(())
}

/// Remove everything but the installed version.
fn discard_others(folder: &Path, installed: &Path) {
  for entry in fs::read_dir(folder).into_iter().flatten().flatten() {
    let path = entry.path();
    if path == installed {
      continue;
    }
    let removed = if path.is_dir() {
      fs::remove_dir_all(&path)
    } else {
      fs::remove_file(&path)
    };
    if let Err(error) = removed {
      log::warn!("could not remove {}: {error}", path.display());
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn the_pinned_release_is_whole() {
    let pins = pins();
    assert!(
      pins
        .version
        .split('.')
        .all(|part| part.parse::<u32>().is_ok())
    );
    for (target, pin) in &pins.files {
      assert!(target.contains('-'), "{target}");
      assert_eq!(pin.sha256.len(), 64, "{target}");
      assert!(
        pin.sha256.chars().all(|c| c.is_ascii_hexdigit()),
        "{target}"
      );
      assert!(pin.size > 1_000_000, "{target}");
    }
    // All or none: a release has a file for every computer.
    assert!(pins.files.is_empty() || pins.files.len() == 6);
  }

  #[test]
  fn only_the_program_and_its_license_are_taken() {
    let folder = tempfile::tempdir().expect("folder");
    let archive = folder.path().join("a.tar.gz.part");
    let gz = flate2::write::GzEncoder::new(
      File::create(&archive).expect("create"),
      flate2::Compression::fast(),
    );
    let mut tar = tar::Builder::new(gz);
    let name = format!("bareapk-1/{NAME}");
    let files = [
      (name.as_str(), "program"),
      ("bareapk-1/LICENSE", "license"),
      ("bareapk-1/NOTICE", "notice"),
      ("bareapk-1/THIRD-PARTY.txt", "more licenses"),
      ("bareapk-1/README.md", "no"),
      ("bareapk-1/lib/bareapk", "no"),
      ("bareapk-1/lib/libbareapk.a", "no"),
    ];
    for (path, text) in files {
      let mut header = tar::Header::new_gnu();
      header.set_size(text.len() as u64);
      header.set_mode(0o644);
      tar
        .append_data(&mut header, path, text.as_bytes())
        .expect("append");
    }
    tar.into_inner().expect("tar").finish().expect("gz");

    let installed = folder.path().join("program").join("1");
    unpack(&archive, &installed).expect("unpack");
    let mut names: Vec<_> = fs::read_dir(&installed)
      .expect("list")
      .flatten()
      .map(|entry| entry.file_name().to_string_lossy().into_owned())
      .collect();
    names.sort();
    assert_eq!(names, ["LICENSE", "NOTICE", "THIRD-PARTY.txt", NAME]);
    assert_eq!(
      fs::read_to_string(installed.join(NAME)).expect("read"),
      "program"
    );
    #[cfg(unix)]
    {
      use std::os::unix::fs::PermissionsExt;
      let mode = fs::metadata(installed.join(NAME))
        .expect("meta")
        .permissions()
        .mode();
      assert_eq!(mode & 0o777, 0o755);
    }

    let older = folder.path().join("program").join("0");
    fs::create_dir_all(&older).expect("older");
    discard_others(&folder.path().join("program"), &installed);
    assert!(!older.exists() && installed.exists());
  }

  #[test]
  fn an_old_linux_is_named_in_plain_words() {
    assert_eq!(glibc_version("glibc 2.41\n"), Some((2, 41)));
    assert_eq!(glibc_version("glibc 2.4"), Some((2, 4)));
    assert_eq!(glibc_version("musl"), None);
    assert_eq!(too_old((2, 35)), None);
    assert_eq!(too_old((3, 0)), None);
    assert!(too_old((2, 4)).is_some());
    let failure = too_old((2, 31)).expect("too old");
    assert_eq!(failure.kind, FailureKind::Unsupported);
    assert!(!failure.message.contains("glibc"), "{failure}");
  }

  #[test]
  fn an_archive_without_the_program_installs_nothing() {
    let folder = tempfile::tempdir().expect("folder");
    let archive = folder.path().join("a.zip.part");
    super::super::apk::testing::zip(&archive, &[("bareapk-1/README.md", b"x")]);
    let installed = folder.path().join("program").join("1");
    assert!(unpack(&archive, &installed).is_err());
    assert!(!installed.exists());
  }
}
