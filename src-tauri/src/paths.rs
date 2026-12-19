//! Where EmuFleet keeps its data on disk, and the one-shot adoption of the
//! `voidhum` trees this app used before the rename.
//!
//! The two roots are resolved once per process into a `OnceLock`, and the
//! migration is what fills it. Every path accessor goes through [`roots`], so
//! nothing can create a directory under the data root before the migration has
//! decided which root this session uses. That ordering used to be a convention
//! (`lib.rs` called [`migrate_legacy_root`] first); an accessor that ran earlier
//! created an empty `emufleet/devices` and `emufleet/sdk`, and that hollow tree
//! then blocked the adoption of the real one for good.
//!
//! A *failed* migration pins the session to the legacy tree: the user gets
//! their devices and their SDK, not an empty app.

use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

/// Directory leaf under the platform data/cache directories.
#[cfg(not(windows))]
const ROOT_DIR_NAME: &str = "emufleet";
/// On Windows the per-user installer puts the app itself in
/// `%LOCALAPPDATA%\EmuFleet`, and the file system ignores case, so the root
/// takes the bundle identifier instead. That folder already holds the app's
/// log and WebView data, and the uninstaller's "delete the application data"
/// box removes it.
#[cfg(windows)]
const ROOT_DIR_NAME: &str = "com.emufleet.desktop";
/// The leaf used before the rename. Adopted once, then never looked at again.
const LEGACY_ROOT_DIR_NAME: &str = "voidhum";
/// Dropped into the data root once the migration has run to completion.
const MIGRATION_MARKER: &str = ".migrated-from-voidhum";
/// Directory under the data root that every SDK tool gets as `HOME`.
const TOOL_HOME_DIR_NAME: &str = "home";
/// The Android user directory inside [`TOOL_HOME_DIR_NAME`]. `adb` 37 reads
/// its key from `$HOME/.android` and honours no other variable, so this is the
/// only layout that keeps adb and the emulator on the same key.
const ANDROID_USER_DIR_NAME: &str = ".android";

/// The (data, cache) roots this session uses, decided by the migration.
static ROOTS: OnceLock<(PathBuf, PathBuf)> = OnceLock::new();

fn env_path(name: &str) -> Option<PathBuf> {
  std::env::var_os(name)
    .filter(|value| !value.is_empty())
    .map(PathBuf::from)
}

/// `VOIDHUM_DATA_DIR` is a DEPRECATED fallback, honoured for one release so an
/// existing launcher script keeps working. The new name always wins.
fn env_data_dir() -> Option<PathBuf> {
  env_path("EMUFLEET_DATA_DIR").or_else(|| env_path("VOIDHUM_DATA_DIR"))
}

/// `VOIDHUM_CACHE_DIR` is a DEPRECATED fallback, honoured for one release.
fn env_cache_dir() -> Option<PathBuf> {
  env_path("EMUFLEET_CACHE_DIR").or_else(|| env_path("VOIDHUM_CACHE_DIR"))
}

/// The operating system's per-user local data directory. On Windows this is
/// `%LOCALAPPDATA%`, not the roaming `%APPDATA%`: the SDK, images and devices
/// are many gigabytes, and a roaming profile would copy them at every sign-in
/// and sign-out. On macOS and Linux it is the same as the data directory.
fn os_data_dir() -> PathBuf {
  dirs::data_local_dir().unwrap_or_else(|| PathBuf::from("."))
}

/// A per-process scratch tree that stands in for the user's home in unit
/// tests. Tests used to resolve the real `~/Library/Application Support`
/// paths, and `ensure_dir` then created an empty `emufleet/devices` and
/// `emufleet/sdk` there: exactly the hollow root that hid the real `voidhum`
/// tree from the migration.
#[cfg(test)]
fn test_sandbox() -> PathBuf {
  std::env::temp_dir().join(format!("emufleet-unit-{}", std::process::id()))
}

#[cfg(not(test))]
fn platform_data_dir() -> PathBuf {
  os_data_dir()
}

#[cfg(test)]
fn platform_data_dir() -> PathBuf {
  test_sandbox().join("data")
}

/// `None` on Windows: its cache directory is `%LOCALAPPDATA%`, the data
/// directory itself, so the cache root goes inside the data root there.
#[cfg(not(test))]
fn platform_cache_dir() -> Option<PathBuf> {
  if cfg!(windows) {
    None
  } else {
    dirs::cache_dir()
  }
}

#[cfg(test)]
fn platform_cache_dir() -> Option<PathBuf> {
  Some(test_sandbox().join("cache"))
}

fn default_data_root() -> PathBuf {
  env_data_dir().unwrap_or_else(|| platform_data_dir().join(ROOT_DIR_NAME))
}

/// Cache root for a given data root. Takes the data root as an argument so the
/// migration can resolve it without touching [`ROOTS`] first.
fn default_cache_root_under(data_root: &Path) -> PathBuf {
  env_cache_dir().unwrap_or_else(|| match platform_cache_dir() {
    Some(dir) => dir.join(ROOT_DIR_NAME),
    None => data_root.join("cache"),
  })
}

/// The pre-rename data root, or `None` when an env override is in force: an
/// override names the root outright, so there is no sibling tree to adopt.
fn legacy_data_root() -> Option<PathBuf> {
  if env_data_dir().is_some() {
    return None;
  }
  Some(platform_data_dir().join(LEGACY_ROOT_DIR_NAME))
}

fn legacy_cache_root() -> Option<PathBuf> {
  if env_cache_dir().is_some() {
    return None;
  }
  // No platform cache directory means the old build never had a stable cache
  // root of its own either; nothing to adopt.
  Some(platform_cache_dir()?.join(LEGACY_ROOT_DIR_NAME))
}

/// The session's roots. The first call runs the migration; every later call
/// returns what it decided.
fn roots() -> &'static (PathBuf, PathBuf) {
  ROOTS.get_or_init(|| {
    let new_data = default_data_root();
    let new_cache = default_cache_root_under(&new_data);
    migrate_roots(
      &new_data,
      legacy_data_root().as_deref(),
      &new_cache,
      legacy_cache_root().as_deref(),
    )
  })
}

fn emufleet_root() -> PathBuf {
  roots().0.clone()
}

fn emufleet_cache_root() -> PathBuf {
  roots().1.clone()
}

fn ensure_dir(dir: PathBuf) -> PathBuf {
  std::fs::create_dir_all(&dir).ok();
  dir
}

pub fn config_dir() -> PathBuf {
  ensure_dir(emufleet_root())
}

pub fn config_file() -> PathBuf {
  config_dir().join("config.json")
}

pub fn devices_dir() -> PathBuf {
  ensure_dir(emufleet_root().join("devices"))
}

pub fn sdk_dir() -> PathBuf {
  ensure_dir(emufleet_root().join("sdk"))
}

/// `HOME` for every SDK tool EmuFleet runs, on Unix.
///
/// Nothing the tools write lands in the user's real home: adb's key pair, the
/// emulator's console token (`$HOME/.emulator_console_auth_token`) and every
/// file the emulator keeps in its user directory stay under the data root.
pub fn tool_home_dir() -> PathBuf {
  ensure_dir(emufleet_root().join(TOOL_HOME_DIR_NAME))
}

/// The managed Android user directory: `ANDROID_USER_HOME`,
/// `ANDROID_EMULATOR_HOME`, and where `adb` keeps `adbkey` on Unix.
///
/// Never `~/.android`. EmuFleet must work, and must keep working, on a machine
/// where Android Studio was never installed or has since been deleted.
pub fn android_user_home() -> PathBuf {
  ensure_dir(tool_home_dir().join(ANDROID_USER_DIR_NAME))
}

pub fn cache_dir() -> PathBuf {
  ensure_dir(emufleet_cache_root())
}

pub fn sdk_archive_cache_dir() -> PathBuf {
  ensure_dir(cache_dir().join("sdk-archives"))
}

/// File name of the local API's bearer token, in the data root.
pub const API_TOKEN_FILE_NAME: &str = "api-token";

/// The local API's bearer token. Owner-only permissions on unix.
pub fn api_token_file() -> PathBuf {
  config_dir().join(API_TOKEN_FILE_NAME)
}

/// Data roots another process (the MCP stdio bridge) may find the running
/// app's files in, most likely first. Read-only: it creates and migrates
/// nothing, so it cannot leave an empty root that blocks adoption.
pub fn data_root_candidates() -> Vec<PathBuf> {
  let mut roots = vec![default_data_root()];
  roots.extend(legacy_data_root());
  roots
}

/// What happened to one root.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Migration {
  /// There was no legacy tree to adopt.
  NothingToAdopt,
  /// A tree already sits at the new root, so the legacy one is left alone.
  ///
  /// Distinct from [`Migration::NothingToAdopt`] on purpose: a legacy tree that
  /// still exists beside an occupied new root must NOT be stamped as migrated,
  /// or the user's real data is stranded there for good.
  NewRootPresent,
  /// The legacy tree now lives at the new root.
  Moved,
  /// The move failed. This session reads and writes the legacy tree instead.
  KeptLegacy,
}

/// Adopt the pre-rename `voidhum` data and cache trees.
///
/// Every path accessor runs this on first use, so calling it is optional; it
/// stays as the explicit first step of `lib.rs` so the decision is logged at a
/// predictable moment. Safe to call more than once; later calls are no-ops.
pub fn migrate_legacy_root() {
  let (data, cache) = roots();
  log::info!(
    "data root: {}, cache root: {}",
    data.display(),
    cache.display()
  );
}

/// The whole migration, expressed over explicit paths so it is testable without
/// the process-wide roots. Returns the (data, cache) roots to use this session.
fn migrate_roots(
  new_data: &Path,
  legacy_data: Option<&Path>,
  new_cache: &Path,
  legacy_cache: Option<&Path>,
) -> (PathBuf, PathBuf) {
  if new_data.join(MIGRATION_MARKER).exists() {
    return (new_data.to_path_buf(), new_cache.to_path_buf());
  }

  let (data_root, data_outcome) = migrate_root(new_data, legacy_data);
  let (cache_root, _) = migrate_root(new_cache, legacy_cache);

  // The marker means "the legacy tree has been dealt with and need never be
  // looked at again". Only an actual move, or the absence of anything to move,
  // earns it. Stamping it after a failure — or over a new root that simply
  // happened to exist while a populated `voidhum` sat beside it — orphaned the
  // user's whole fleet with no code path left that would ever find it.
  if !matches!(data_outcome, Migration::Moved | Migration::NothingToAdopt) {
    return (data_root, cache_root);
  }

  repoint_device_pointers(&data_root.join("devices"));
  if let Some(legacy) = legacy_data {
    repoint_sdk_path(&data_root.join("config.json"), legacy, &data_root);
  }
  let _ = fs::create_dir_all(&data_root);
  let _ = fs::write(
    data_root.join(MIGRATION_MARKER),
    b"EmuFleet adopted the previous voidhum directory. Delete to re-run.\n",
  );
  (data_root, cache_root)
}

/// Move `legacy` onto `new_root` and report which of the two to use. A failure
/// resolves to the legacy path, never to an empty new root.
fn migrate_root(new_root: &Path, legacy: Option<&Path>) -> (PathBuf, Migration) {
  migrate_root_with(new_root, legacy, copy_dir_all)
}

/// [`migrate_root`] with the copy injected, so the interrupted-copy case is
/// testable without killing the process mid-migration.
///
/// The copy never writes to `new_root` directly. It fills a staging sibling and
/// only then renames it into place, so a copy that dies part way through — a
/// crash, a power cut, a full disk, one unreadable file — leaves NOTHING at
/// `new_root`. That is what makes `new_root.exists()` a sound test for "already
/// migrated": before, a half-copied tree at the destination was adopted on the
/// next launch, stamped with the marker, and the intact `voidhum` tree beside
/// it was never read again.
fn migrate_root_with(
  new_root: &Path,
  legacy: Option<&Path>,
  copy: impl Fn(&Path, &Path) -> std::io::Result<()>,
) -> (PathBuf, Migration) {
  let Some(legacy) = legacy else {
    return (new_root.to_path_buf(), Migration::NothingToAdopt);
  };
  if new_root.exists() {
    // A root holding nothing but empty directories and Finder or Explorer
    // litter is not a migrated tree. An earlier build's `ensure_dir` made
    // exactly that (`emufleet/devices` and `emufleet/sdk`, both empty), and
    // treating it as present left the user on an empty app beside a full
    // `voidhum` tree. Only that skeleton is removed; one real file anywhere
    // under it and the root counts as present, as before.
    if !legacy.is_dir() || !is_hollow(new_root) {
      return (new_root.to_path_buf(), Migration::NewRootPresent);
    }
    if remove_hollow(new_root).is_err() {
      // Something appeared, or could not be removed. Never adopt the empty
      // root over the real one: use the legacy tree where it is.
      return (legacy.to_path_buf(), Migration::KeptLegacy);
    }
  }
  if !legacy.is_dir() {
    return (new_root.to_path_buf(), Migration::NothingToAdopt);
  }
  if let Some(parent) = new_root.parent() {
    let _ = fs::create_dir_all(parent);
  }

  // Same volume: atomic and instant, even for a 10 GB SDK tree.
  if fs::rename(legacy, new_root).is_ok() {
    return (new_root.to_path_buf(), Migration::Moved);
  }

  // Any refusal lands here: a locked file on Windows, a permission problem, a
  // mount point. The legacy tree stays put — it is the only copy of the user's
  // data until the new one is complete.
  let staging = staging_dir(new_root);
  // A staging directory can only be our own leftover from a copy that died.
  let _ = fs::remove_dir_all(&staging);
  match copy(legacy, &staging).and_then(|()| fs::rename(&staging, new_root)) {
    Ok(()) => (new_root.to_path_buf(), Migration::Moved),
    Err(_) => {
      let _ = fs::remove_dir_all(&staging);
      (legacy.to_path_buf(), Migration::KeptLegacy)
    }
  }
}

/// Files an operating system drops into any folder a file manager has shown.
/// They carry no user data.
fn is_os_junk(name: &OsStr) -> bool {
  let Some(name) = name.to_str() else {
    return false;
  };
  const JUNK: &[&str] = &[".DS_Store", ".localized", "Thumbs.db", "desktop.ini"];
  // `._name` is an AppleDouble metadata file written beside a real file on a
  // volume without extended attributes.
  name.starts_with("._") || JUNK.iter().any(|junk| junk.eq_ignore_ascii_case(name))
}

/// True when `dir` holds only empty directories and OS junk files, at any
/// depth. A symlink, an unreadable entry, or any other file makes it real.
fn is_hollow(dir: &Path) -> bool {
  let Ok(entries) = fs::read_dir(dir) else {
    return false;
  };
  for entry in entries {
    let Ok(entry) = entry else {
      return false;
    };
    let Ok(kind) = entry.file_type() else {
      return false;
    };
    let hollow = if kind.is_dir() {
      is_hollow(&entry.path())
    } else {
      kind.is_file() && is_os_junk(&entry.file_name())
    };
    if !hollow {
      return false;
    }
  }
  true
}

/// Remove a tree [`is_hollow`] accepted, re-checking every entry as it goes.
///
/// It deletes only junk files and directories, and a directory only with
/// `remove_dir`, which refuses one that is not empty. A real file that appears
/// after the check therefore stops the removal instead of being deleted.
fn remove_hollow(dir: &Path) -> std::io::Result<()> {
  for entry in fs::read_dir(dir)? {
    let entry = entry?;
    let path = entry.path();
    let kind = entry.file_type()?;
    if kind.is_dir() {
      remove_hollow(&path)?;
    } else if kind.is_file() && is_os_junk(&entry.file_name()) {
      fs::remove_file(&path)?;
    } else {
      return Err(std::io::Error::other(format!(
        "{} holds real data",
        path.display()
      )));
    }
  }
  fs::remove_dir(dir)
}

/// Where a copy-based migration builds the new tree before publishing it.
fn staging_dir(new_root: &Path) -> PathBuf {
  let mut name = new_root.file_name().unwrap_or_default().to_os_string();
  name.push(".migrating");
  new_root.with_file_name(name)
}

fn copy_dir_all(from: &Path, to: &Path) -> std::io::Result<()> {
  fs::create_dir_all(to)?;
  for entry in fs::read_dir(from)? {
    let entry = entry?;
    let source = entry.path();
    let destination = to.join(entry.file_name());
    let kind = entry.file_type()?;
    if kind.is_dir() {
      copy_dir_all(&source, &destination)?;
    } else if kind.is_symlink() {
      copy_symlink(&source, &destination)?;
    } else {
      // `fs::copy` carries the permission bits, which the SDK's binaries need.
      fs::copy(&source, &destination)?;
    }
  }
  Ok(())
}

#[cfg(unix)]
fn copy_symlink(source: &Path, destination: &Path) -> std::io::Result<()> {
  let target = fs::read_link(source)?;
  std::os::unix::fs::symlink(target, destination)
}

#[cfg(not(unix))]
fn copy_symlink(source: &Path, destination: &Path) -> std::io::Result<()> {
  // Recreating a link needs elevated rights on Windows, so follow it instead.
  if fs::metadata(source)?.is_dir() {
    copy_dir_all(source, destination)
  } else {
    fs::copy(source, destination).map(|_| ())
  }
}

/// Point every AVD pointer `.ini` at its directory under `devices_dir`.
///
/// `path.rel` is left exactly as it was: it is already relative to this
/// directory, and whether the emulator prefers it is unverified. `path=` is
/// rewritten unconditionally so the absolute form is right either way. The
/// AVD's own `config.ini` needs nothing: `image.sysdir.1` is relative to the
/// SDK root and `skin.path` is `_no_skin`.
fn repoint_device_pointers(devices_dir: &Path) -> usize {
  let Ok(entries) = fs::read_dir(devices_dir) else {
    return 0;
  };
  let base = devices_dir
    .canonicalize()
    .unwrap_or_else(|_| devices_dir.to_path_buf());
  let mut rewritten = 0;
  for entry in entries.flatten() {
    let pointer = entry.path();
    if pointer.extension().and_then(|ext| ext.to_str()) != Some("ini") {
      continue;
    }
    let Some(stem) = pointer.file_stem().and_then(|stem| stem.to_str()) else {
      continue;
    };
    let avd_dir = base.join(format!("{stem}.avd"));
    let Some(avd_dir) = avd_dir.to_str() else {
      continue;
    };
    let Ok(body) = fs::read_to_string(&pointer) else {
      continue;
    };
    if let Some(updated) = repoint_pointer_body(&body, avd_dir)
      && fs::write(&pointer, updated).is_ok()
    {
      rewritten += 1;
    }
  }
  rewritten
}

/// Rewrite the `path=` line, preserving every other line and the file's own
/// line endings. `None` when the file already says the right thing.
fn repoint_pointer_body(body: &str, avd_dir: &str) -> Option<String> {
  let wanted = format!("path={avd_dir}");
  let mut changed = false;
  let mut out = String::with_capacity(body.len());
  for raw in body.split_inclusive('\n') {
    let (line, ending) = match raw.strip_suffix('\n') {
      Some(rest) => match rest.strip_suffix('\r') {
        Some(rest) => (rest, "\r\n"),
        None => (rest, "\n"),
      },
      None => (raw, ""),
    };
    if line.starts_with("path=") {
      changed |= line != wanted;
      out.push_str(&wanted);
    } else {
      out.push_str(line);
    }
    out.push_str(ending);
  }
  changed.then_some(out)
}

/// Follow `config.sdk_path` across the move when it named the legacy root.
///
/// Nothing reads the stored value to find the SDK (`sdk::detect_sdk` always
/// uses [`sdk_dir`]), and `ConfigStore::load` repairs any value that is not
/// the managed SDK. This only keeps the file truthful straight after the move;
/// a path outside the legacy root is left for that repair.
fn repoint_sdk_path(config_file: &Path, legacy_root: &Path, new_root: &Path) -> bool {
  let Ok(body) = fs::read_to_string(config_file) else {
    return false;
  };
  let Ok(mut config) = serde_json::from_str::<serde_json::Value>(&body) else {
    return false;
  };
  let Some(stored) = config.get("sdk_path").and_then(|value| value.as_str()) else {
    return false;
  };
  let stored = PathBuf::from(stored);
  let Ok(tail) = stored.strip_prefix(legacy_root) else {
    return false;
  };
  let moved = new_root.join(tail);
  let Some(moved) = moved.to_str() else {
    return false;
  };
  config["sdk_path"] = serde_json::Value::String(moved.to_string());
  let Ok(text) = serde_json::to_string_pretty(&config) else {
    return false;
  };
  fs::write(config_file, text).is_ok()
}

#[cfg(test)]
mod tests {
  use super::{
    MIGRATION_MARKER, Migration, android_user_home, config_dir, config_file, devices_dir,
    emufleet_cache_root, emufleet_root, env_path, is_hollow, is_os_junk, migrate_root_with,
    migrate_roots, os_data_dir, remove_hollow, repoint_pointer_body, sdk_archive_cache_dir,
    sdk_dir, tool_home_dir,
  };
  use std::ffi::OsStr;
  use std::fs;
  use std::path::{Path, PathBuf};
  use tempfile::TempDir;

  #[test]
  fn all_paths_share_emufleet_root() {
    let root = emufleet_root();
    assert!(sdk_dir().starts_with(&root));
    assert!(devices_dir().starts_with(&root));
    assert!(config_file().starts_with(&root));
    assert!(config_dir().starts_with(&root));
  }

  #[test]
  fn paths_have_expected_leaves() {
    assert!(sdk_dir().ends_with("sdk"));
    assert!(devices_dir().ends_with("devices"));
    assert!(config_file().ends_with("config.json"));
  }

  #[test]
  fn archive_cache_has_stable_leaf() {
    assert!(sdk_archive_cache_dir().starts_with(emufleet_cache_root()));
    assert!(sdk_archive_cache_dir().ends_with("sdk-archives"));
  }

  #[test]
  fn unset_environment_path_is_absent() {
    assert!(env_path("EMUFLEET_TEST_VARIABLE_THAT_DOES_NOT_EXIST").is_none());
  }

  #[test]
  #[cfg(target_os = "macos")]
  fn macos_root_lives_in_application_support() {
    let root = os_data_dir().join(super::ROOT_DIR_NAME);
    let s = root.to_string_lossy();
    assert!(
      s.contains("Application Support"),
      "expected macOS Application Support path, got {s}"
    );
    assert!(s.ends_with("emufleet"));
  }

  /// The unit tests must never resolve, let alone create, the user's real
  /// data root. They did, and the empty `devices/` and `sdk/` they left behind
  /// are what hid the real `voidhum` tree from the migration.
  #[test]
  fn tests_never_touch_the_real_data_root() {
    if std::env::var_os("EMUFLEET_DATA_DIR").is_some()
      || std::env::var_os("VOIDHUM_DATA_DIR").is_some()
    {
      return;
    }
    let root = emufleet_root();
    assert!(
      root.starts_with(std::env::temp_dir()),
      "tests resolved {} instead of a temporary sandbox",
      root.display()
    );
    // On Windows the temporary directory is inside `%LOCALAPPDATA%`, so only
    // the real root itself is ruled out.
    assert!(!root.starts_with(os_data_dir().join(super::ROOT_DIR_NAME)));
  }

  #[test]
  fn the_tool_home_and_android_user_home_live_under_the_data_root() {
    let root = emufleet_root();
    assert!(tool_home_dir().starts_with(&root));
    assert_eq!(android_user_home(), tool_home_dir().join(".android"));
    assert!(android_user_home().is_dir());
  }

  /// A populated legacy tree: one device, its pointer .ini, and a config.json
  /// whose sdk_path still names the legacy root.
  fn seed_legacy_tree(legacy: &Path) {
    let devices = legacy.join("devices");
    fs::create_dir_all(devices.join("voidhum_abc.avd")).expect("mkdir avd");
    fs::write(
      devices.join("voidhum_abc.avd/config.ini"),
      b"AvdId=voidhum_abc",
    )
    .expect("write config.ini");
    fs::write(
      devices.join("voidhum_abc.ini"),
      format!(
        "avd.ini.encoding=UTF-8\npath={}/devices/voidhum_abc.avd\npath.rel=voidhum_abc.avd\ntarget=android-34\n",
        legacy.display()
      ),
    )
    .expect("write pointer");
    fs::create_dir_all(legacy.join("sdk/emulator")).expect("mkdir sdk");
    // Through serde, so a Windows path is escaped.
    let config = serde_json::json!({ "sdk_path": legacy.join("sdk"), "default_api_level": 34 });
    fs::write(legacy.join("config.json"), config.to_string()).expect("write config.json");
  }

  fn run_migration(new_data: &Path, legacy_data: &Path) -> PathBuf {
    let new_cache = new_data.with_file_name("cache-new");
    let (data_root, _) = migrate_roots(new_data, Some(legacy_data), &new_cache, None);
    data_root
  }

  #[test]
  fn legacy_root_is_adopted_when_the_new_root_is_absent() {
    let home = TempDir::new().expect("tempdir");
    let legacy = home.path().join("voidhum");
    let new_root = home.path().join("emufleet");
    seed_legacy_tree(&legacy);

    let resolved = run_migration(&new_root, &legacy);

    assert_eq!(resolved, new_root);
    assert!(new_root.join("devices/voidhum_abc.avd/config.ini").exists());
    assert!(new_root.join("sdk/emulator").exists());
    assert!(new_root.join(MIGRATION_MARKER).exists());
    assert!(!legacy.exists(), "the legacy tree should have been moved");
  }

  #[test]
  fn cache_root_is_adopted_too() {
    let home = TempDir::new().expect("tempdir");
    let legacy_cache = home.path().join("Caches/voidhum");
    let new_cache = home.path().join("Caches/emufleet");
    fs::create_dir_all(legacy_cache.join("sdk-archives")).expect("mkdir");
    fs::write(legacy_cache.join("sdk-archives/a.zip"), b"stub").expect("write");

    let (_, cache_root) = migrate_roots(
      &home.path().join("emufleet"),
      None,
      &new_cache,
      Some(&legacy_cache),
    );

    assert_eq!(cache_root, new_cache);
    assert!(new_cache.join("sdk-archives/a.zip").exists());
  }

  #[test]
  fn pointer_ini_path_is_rewritten_and_path_rel_is_untouched() {
    let home = TempDir::new().expect("tempdir");
    let legacy = home.path().join("voidhum");
    let new_root = home.path().join("emufleet");
    seed_legacy_tree(&legacy);

    run_migration(&new_root, &legacy);

    let body = fs::read_to_string(new_root.join("devices/voidhum_abc.ini")).expect("read pointer");
    let expected = new_root
      .join("devices")
      .canonicalize()
      .expect("canonicalize devices dir")
      .join("voidhum_abc.avd");
    assert!(
      body.contains(&format!("path={}\n", expected.display())),
      "pointer still says: {body}"
    );
    assert!(body.contains("path.rel=voidhum_abc.avd"));
    assert!(!body.contains(&format!("path={}", legacy.display())));
    assert!(body.contains("target=android-34"));
  }

  #[test]
  fn config_sdk_path_follows_the_move() {
    let home = TempDir::new().expect("tempdir");
    let legacy = home.path().join("voidhum");
    let new_root = home.path().join("emufleet");
    seed_legacy_tree(&legacy);

    run_migration(&new_root, &legacy);

    let config: serde_json::Value =
      serde_json::from_str(&fs::read_to_string(new_root.join("config.json")).expect("read"))
        .expect("parse config");
    assert_eq!(
      config["sdk_path"].as_str().expect("sdk_path"),
      new_root.join("sdk").to_str().expect("utf-8")
    );
    assert_eq!(config["default_api_level"], 34);
  }

  #[test]
  fn an_sdk_path_outside_the_legacy_root_is_left_alone() {
    let home = TempDir::new().expect("tempdir");
    let legacy = home.path().join("voidhum");
    let new_root = home.path().join("emufleet");
    seed_legacy_tree(&legacy);
    fs::write(
      legacy.join("config.json"),
      "{\n  \"sdk_path\": \"/opt/android-sdk\"\n}\n",
    )
    .expect("write config.json");

    run_migration(&new_root, &legacy);

    let config: serde_json::Value =
      serde_json::from_str(&fs::read_to_string(new_root.join("config.json")).expect("read"))
        .expect("parse config");
    assert_eq!(config["sdk_path"], "/opt/android-sdk");
  }

  #[test]
  fn the_marker_stops_a_second_run() {
    let home = TempDir::new().expect("tempdir");
    let legacy = home.path().join("voidhum");
    let new_root = home.path().join("emufleet");
    seed_legacy_tree(&legacy);
    run_migration(&new_root, &legacy);

    // A pointer the user (or the emulator) has since repointed by hand. A
    // second migration pass must not touch it.
    let pointer = new_root.join("devices/voidhum_abc.ini");
    fs::write(
      &pointer,
      "avd.ini.encoding=UTF-8\npath=/somewhere/else.avd\n",
    )
    .expect("write");
    // And a fresh legacy tree that must not be adopted a second time.
    seed_legacy_tree(&legacy);

    let resolved = run_migration(&new_root, &legacy);

    assert_eq!(resolved, new_root);
    assert_eq!(
      fs::read_to_string(&pointer).expect("read pointer"),
      "avd.ini.encoding=UTF-8\npath=/somewhere/else.avd\n"
    );
    assert!(legacy.exists(), "second legacy tree should be untouched");
  }

  #[test]
  fn a_failed_migration_keeps_using_the_legacy_root() {
    let home = TempDir::new().expect("tempdir");
    let legacy = home.path().join("voidhum");
    seed_legacy_tree(&legacy);
    // The new root cannot be created: its parent is a regular file, so both
    // the rename and the recursive copy fail.
    let blocker = home.path().join("blocker");
    fs::write(&blocker, b"not a directory").expect("write blocker");
    let new_root = blocker.join("emufleet");

    let resolved = run_migration(&new_root, &legacy);

    assert_eq!(resolved, legacy, "must fall back to the legacy root");
    assert!(
      legacy.join("devices/voidhum_abc.avd/config.ini").exists(),
      "legacy data must survive a failed migration"
    );
    assert!(
      !legacy.join(MIGRATION_MARKER).exists(),
      "a failed migration must stay retryable"
    );
  }

  /// A copy that dies part way through must leave nothing at the destination,
  /// so the next launch retries the adoption instead of adopting the wreckage.
  ///
  /// The rename is refused here the way Windows refuses one over a locked AVD:
  /// the source cannot be unlinked, so the copy path runs. Everything the
  /// migration then writes goes to a staging sibling first.
  #[cfg(unix)]
  #[test]
  fn an_interrupted_copy_leaves_no_partial_tree_at_the_new_root() {
    use std::os::unix::fs::PermissionsExt;
    let legacy_home = TempDir::new().expect("tempdir");
    let new_home = TempDir::new().expect("tempdir");
    let legacy = legacy_home.path().join("voidhum");
    let new_root = new_home.path().join("emufleet");
    seed_legacy_tree(&legacy);

    // Stands in for the machine dying part way through the copy: some files
    // land, and nothing after that runs — no error handling, no cleanup.
    let interrupted_copy = |from: &Path, to: &Path| -> std::io::Result<()> {
      fs::create_dir_all(to.join("devices")).expect("mkdir");
      fs::write(to.join("devices/half.ini"), b"partial").expect("write");
      let _ = from;
      panic!("the machine went away mid-copy");
    };

    let refuse_rename = |on: bool| {
      let mode = if on { 0o555 } else { 0o755 };
      fs::set_permissions(legacy_home.path(), fs::Permissions::from_mode(mode)).expect("chmod");
    };

    refuse_rename(true);
    let died = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
      super::migrate_root_with(&new_root, Some(&legacy), interrupted_copy)
    }));
    refuse_rename(false);
    if let Ok((_, super::Migration::Moved)) = died {
      // Running as root, where no permission bit refuses the rename, so the
      // copy path was never taken.
      return;
    }
    assert!(died.is_err(), "the copy was supposed to be interrupted");

    assert!(
      !new_root.exists(),
      "a partial tree at the new root is adopted forever on the next launch"
    );
    assert!(legacy.join("devices/voidhum_abc.avd/config.ini").exists());

    // And the retry, with a copy that survives, adopts everything — including
    // clearing the leftover staging tree the interrupted run left behind.
    refuse_rename(true);
    let (retried, outcome) =
      super::migrate_root_with(&new_root, Some(&legacy), super::copy_dir_all);
    refuse_rename(false);
    assert_eq!(retried, new_root);
    assert_eq!(outcome, super::Migration::Moved);
    assert!(new_root.join("devices/voidhum_abc.avd/config.ini").exists());
    assert!(new_root.join("sdk/emulator").exists());
    assert!(!super::staging_dir(&new_root).exists());
  }

  /// A new root that exists beside a populated legacy tree, with no marker, is
  /// not proof the migration ever ran. Stamping it strands the legacy data.
  #[test]
  fn an_unmigrated_new_root_is_never_stamped_as_migrated() {
    let home = TempDir::new().expect("tempdir");
    let legacy = home.path().join("voidhum");
    let new_root = home.path().join("emufleet");
    seed_legacy_tree(&legacy);
    // Whatever put it there — an interrupted copy from an older build, an
    // earlier install — it carries no marker, and it holds a real file, so it
    // is not the hollow skeleton the migration may clear.
    fs::create_dir_all(new_root.join("devices")).expect("mkdir");
    fs::write(new_root.join("devices/devices.json"), b"{}").expect("write");

    run_migration(&new_root, &legacy);

    assert!(
      !new_root.join(MIGRATION_MARKER).exists(),
      "the marker would stop every future launch from ever adopting {}",
      legacy.display()
    );
    assert!(
      legacy.join("devices/voidhum_abc.avd/config.ini").exists(),
      "the legacy data must still be there to adopt"
    );
    assert!(legacy.join("sdk/emulator").exists());
  }

  /// A new root that holds nothing but empty directories and OS litter,
  /// which is what an earlier build's `ensure_dir` calls left on a real Mac.
  fn seed_hollow_root(root: &Path) {
    fs::create_dir_all(root.join("devices")).expect("mkdir devices");
    fs::create_dir_all(root.join("sdk/system-images/android-34")).expect("mkdir sdk");
    fs::write(root.join(".DS_Store"), b"\0\0\0\x01Bud1").expect("write .DS_Store");
    fs::write(root.join("sdk/Thumbs.db"), b"thumbs").expect("write Thumbs.db");
    fs::write(root.join("devices/desktop.ini"), b"[.ShellClassInfo]").expect("write desktop.ini");
  }

  #[test]
  fn a_hollow_new_root_is_replaced_by_the_legacy_tree() {
    let home = TempDir::new().expect("tempdir");
    let legacy = home.path().join("voidhum");
    let new_root = home.path().join("emufleet");
    seed_legacy_tree(&legacy);
    seed_hollow_root(&new_root);

    let resolved = run_migration(&new_root, &legacy);

    assert_eq!(resolved, new_root);
    assert!(new_root.join("devices/voidhum_abc.avd/config.ini").exists());
    assert!(new_root.join("sdk/emulator").is_dir());
    assert!(new_root.join("config.json").is_file());
    assert!(new_root.join(MIGRATION_MARKER).exists());
    assert!(!legacy.exists(), "the legacy tree should have been moved");
    assert!(
      !new_root.join(".DS_Store").exists(),
      "the hollow root's litter must not survive into the adopted tree"
    );
  }

  #[test]
  fn a_new_root_with_one_real_file_is_not_hollow() {
    let home = TempDir::new().expect("tempdir");
    let legacy = home.path().join("voidhum");
    let new_root = home.path().join("emufleet");
    seed_legacy_tree(&legacy);
    seed_hollow_root(&new_root);
    let real = new_root.join("sdk/system-images/android-34/notes.txt");
    fs::write(&real, b"mine").expect("write real file");

    assert!(!is_hollow(&new_root));
    let (resolved, outcome) = migrate_root_with(&new_root, Some(&legacy), super::copy_dir_all);

    assert_eq!(outcome, Migration::NewRootPresent);
    assert_eq!(resolved, new_root);
    assert_eq!(fs::read(&real).expect("real file kept"), b"mine");
    assert!(
      new_root.join(".DS_Store").exists(),
      "nothing may be cleaned up"
    );
    assert!(legacy.join("devices/voidhum_abc.avd/config.ini").exists());
    assert!(!new_root.join(MIGRATION_MARKER).exists());
  }

  #[test]
  fn a_new_root_with_a_config_file_is_not_hollow() {
    let home = TempDir::new().expect("tempdir");
    let root = home.path().join("emufleet");
    fs::create_dir_all(root.join("devices")).expect("mkdir");
    fs::write(root.join("config.json"), b"{}").expect("write");
    assert!(!is_hollow(&root));
  }

  #[cfg(unix)]
  #[test]
  fn a_symlink_makes_a_root_real() {
    let home = TempDir::new().expect("tempdir");
    let root = home.path().join("emufleet");
    fs::create_dir_all(&root).expect("mkdir");
    std::os::unix::fs::symlink("/nowhere", root.join("sdk")).expect("symlink");
    assert!(!is_hollow(&root));
  }

  #[test]
  fn an_empty_or_junk_only_tree_is_hollow() {
    let home = TempDir::new().expect("tempdir");
    let root = home.path().join("emufleet");
    seed_hollow_root(&root);
    fs::write(root.join("._config.json"), b"appledouble").expect("write");
    assert!(is_hollow(&root));
    assert!(
      !is_hollow(&home.path().join("missing")),
      "a missing dir is not hollow"
    );
  }

  #[test]
  fn os_junk_names_are_recognised_and_real_names_are_not() {
    for junk in [
      ".DS_Store",
      "Thumbs.db",
      "thumbs.db",
      "desktop.ini",
      "._x",
      ".localized",
    ] {
      assert!(is_os_junk(OsStr::new(junk)), "{junk}");
    }
    for real in [
      "config.json",
      "devices.json",
      "adbkey",
      "DS_Store",
      "x.DS_Store",
    ] {
      assert!(!is_os_junk(OsStr::new(real)), "{real}");
    }
  }

  #[test]
  fn removing_a_hollow_tree_never_deletes_a_real_file() {
    let home = TempDir::new().expect("tempdir");
    let root = home.path().join("emufleet");
    seed_hollow_root(&root);
    // Arrives between the check and the removal.
    let late = root.join("devices/devices.json");
    fs::write(&late, b"{}").expect("write");

    assert!(remove_hollow(&root).is_err());
    assert_eq!(fs::read(&late).expect("kept"), b"{}");
    assert!(root.exists());
  }

  #[cfg(unix)]
  #[test]
  fn a_hollow_root_that_cannot_be_cleared_falls_back_to_the_legacy_tree() {
    use std::os::unix::fs::PermissionsExt;
    let home = TempDir::new().expect("tempdir");
    let legacy = home.path().join("voidhum");
    let new_root = home.path().join("emufleet");
    seed_legacy_tree(&legacy);
    seed_hollow_root(&new_root);
    // The junk file inside cannot be unlinked, so the skeleton cannot go.
    let locked = new_root.join("devices");
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o555)).expect("chmod");
    let (resolved, outcome) = migrate_root_with(&new_root, Some(&legacy), super::copy_dir_all);
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o755)).expect("chmod");
    if outcome == Migration::Moved {
      // Running as root: no permission bit refuses the unlink.
      return;
    }

    assert_eq!(outcome, Migration::KeptLegacy);
    assert_eq!(
      resolved, legacy,
      "an empty root must never win over real data"
    );
    assert!(legacy.join("devices/voidhum_abc.avd/config.ini").exists());
  }

  #[test]
  fn a_hollow_cache_root_is_replaced_too() {
    let home = TempDir::new().expect("tempdir");
    let legacy_cache = home.path().join("Caches/voidhum");
    let new_cache = home.path().join("Caches/emufleet");
    fs::create_dir_all(legacy_cache.join("sdk-archives")).expect("mkdir");
    fs::write(legacy_cache.join("sdk-archives/a.zip"), b"stub").expect("write");
    fs::create_dir_all(new_cache.join("sdk-archives")).expect("mkdir");
    fs::write(new_cache.join(".DS_Store"), b"x").expect("write");

    let (_, cache_root) = migrate_roots(
      &home.path().join("emufleet"),
      None,
      &new_cache,
      Some(&legacy_cache),
    );

    assert_eq!(cache_root, new_cache);
    assert!(new_cache.join("sdk-archives/a.zip").exists());
  }

  #[test]
  fn pointer_rewrite_preserves_crlf_and_reports_no_op() {
    let body = "avd.ini.encoding=UTF-8\r\npath=C:\\old\\a.avd\r\npath.rel=a.avd\r\n";
    let updated = repoint_pointer_body(body, "D:\\new\\a.avd").expect("rewritten");
    assert_eq!(
      updated,
      "avd.ini.encoding=UTF-8\r\npath=D:\\new\\a.avd\r\npath.rel=a.avd\r\n"
    );
    assert!(repoint_pointer_body(&updated, "D:\\new\\a.avd").is_none());
  }
}
