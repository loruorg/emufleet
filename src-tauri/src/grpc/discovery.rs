//! Where a running emulator says its gRPC port and token are.
//!
//! Each emulator writes one discovery file while it runs, and deletes it when
//! it exits. Captured on emulator 36.2.12 (token removed):
//!
//! ```text
//! $ cat ~/Library/Caches/TemporaryItems/avd/running/pid_32964.ini
//! port.serial=5960
//! port.adb=5961
//! avd.name=p8probe
//! grpc.token=…
//! grpc.port=17960
//! ```
//!
//! The file is `pid_<pid>.ini`; the emulator's help says `pid_<pid>_info.ini`,
//! so any `pid_*.ini` is read. The folder is under the `HOME` the emulator
//! got: on macOS `$HOME/Library/Caches/TemporaryItems/avd/running`, on Linux
//! `$XDG_RUNTIME_DIR/avd/running`, on Windows `%LOCALAPPDATA%\Temp\avd\running`.
//! This app starts emulators with its own `HOME` on Unix, so that folder is
//! read first, then the user's.
//!
//! A crashed emulator leaves its file behind, so a match must name the same
//! console port and AVD, and the newest file wins.
//!
//! `avd.name` is the display name the user gave the device ("Pixel 10"), not
//! the AVD's own name. The AVD's own name is the folder in `avd.dir`
//! (`.../emufleet_<id>.avd`), so that folder is what is matched. Captured on
//! emulator 37.2.13 with a renamed device.

use crate::runtime::proc::ManagedEnv;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// How to reach one emulator's gRPC service.
#[derive(Clone, PartialEq, Eq)]
pub struct Endpoint {
  pub port: u16,
  /// `None` when the emulator was started without `-grpc-use-token`.
  pub token: Option<String>,
}

impl std::fmt::Debug for Endpoint {
  /// The token is a credential, so it never reaches a log.
  fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    f.debug_struct("Endpoint")
      .field("port", &self.port)
      .field("token", &self.token.as_ref().map(|_| "<set>"))
      .finish()
  }
}

/// What one discovery file says. Pure.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
  pub console_port: u16,
  /// The AVD's own name: the folder in `avd.dir` without `.avd`, else
  /// `avd.name` for a file with no `avd.dir`.
  pub avd_name: String,
  pub endpoint: Endpoint,
}

/// Read one discovery file. `None` when it names no console port or no gRPC
/// port. Pure.
pub fn parse(text: &str) -> Option<Entry> {
  let value = |key: &str| {
    text.lines().find_map(|line| {
      let (name, value) = line.split_once('=')?;
      (name.trim() == key).then(|| value.trim().to_string())
    })
  };
  Some(Entry {
    console_port: value("port.serial")?.parse().ok()?,
    avd_name: value("avd.dir")
      .and_then(|dir| avd_of_dir(&dir))
      .or_else(|| value("avd.name"))
      .unwrap_or_default(),
    endpoint: Endpoint {
      port: value("grpc.port")?.parse().ok()?,
      token: value("grpc.token").filter(|token| !token.is_empty()),
    },
  })
}

/// The AVD name in an AVD folder path: `/x/emufleet_1.avd` gives
/// `emufleet_1`. Either separator, so a Windows path reads the same. Pure.
fn avd_of_dir(dir: &str) -> Option<String> {
  let folder = dir
    .trim_end_matches(['/', '\\'])
    .rsplit(['/', '\\'])
    .next()?;
  let name = folder.strip_suffix(".avd").unwrap_or(folder);
  (!name.is_empty()).then(|| name.to_string())
}

/// The newest entry for this console port and AVD. Pure.
pub fn pick(
  entries: Vec<(SystemTime, Entry)>,
  console_port: u16,
  avd_name: &str,
) -> Option<Endpoint> {
  entries
    .into_iter()
    .filter(|(_, entry)| entry.console_port == console_port && entry.avd_name == avd_name)
    .max_by_key(|(modified, _)| *modified)
    .map(|(_, entry)| entry.endpoint)
}

/// The folders that may hold discovery files, in the order they are read.
fn folders() -> Vec<PathBuf> {
  let mut homes: Vec<PathBuf> = Vec::new();
  if cfg!(unix) {
    homes.push(ManagedEnv::current().tool_home.clone());
  }
  homes.extend(dirs::home_dir());
  let mut folders: Vec<PathBuf> = Vec::new();
  if cfg!(target_os = "macos") {
    folders.extend(homes.iter().map(|home| {
      home
        .join("Library")
        .join("Caches")
        .join("TemporaryItems")
        .join("avd")
        .join("running")
    }));
  } else if cfg!(windows) {
    folders.extend(dirs::data_local_dir().map(|dir| dir.join("Temp").join("avd").join("running")));
    folders.push(std::env::temp_dir().join("avd").join("running"));
  } else {
    folders.extend(
      std::env::var_os("XDG_RUNTIME_DIR").map(|dir| PathBuf::from(dir).join("avd").join("running")),
    );
  }
  folders.dedup();
  folders
}

/// Every discovery file in one folder, with its change time.
fn read_folder(folder: &Path) -> Vec<(SystemTime, Entry)> {
  let Ok(listing) = std::fs::read_dir(folder) else {
    return Vec::new();
  };
  listing
    .flatten()
    .filter(|item| {
      let name = item.file_name();
      let name = name.to_string_lossy();
      name.starts_with("pid_") && name.ends_with(".ini")
    })
    .filter_map(|item| {
      let modified = item.metadata().and_then(|meta| meta.modified()).ok()?;
      let entry = parse(&std::fs::read_to_string(item.path()).ok()?)?;
      Some((modified, entry))
    })
    .collect()
}

/// The gRPC endpoint of the emulator on this console port, running this AVD.
/// Reads files only, so it is cheap; `None` when no emulator says it has one.
pub fn find(console_port: u16, avd_name: &str) -> Option<Endpoint> {
  let entries = folders()
    .iter()
    .flat_map(|folder| read_folder(folder))
    .collect();
  pick(entries, console_port, avd_name)
}

#[cfg(test)]
mod tests {
  use super::*;
  use std::time::Duration;

  const FILE: &str = "emulator.build=14214601\navd.id=p8probe\nport.serial=5960\nport.adb=5961\n\
                      avd.name=p8probe\ngrpc.token=abc123\ngrpc.port=17960\n";

  #[test]
  fn a_discovery_file_gives_the_port_and_the_token() {
    let entry = parse(FILE).expect("parsed");
    assert_eq!(entry.console_port, 5960);
    assert_eq!(entry.avd_name, "p8probe");
    assert_eq!(entry.endpoint.port, 17960);
    assert_eq!(entry.endpoint.token.as_deref(), Some("abc123"));
  }

  /// The emulator writes the display name as `avd.name`. Matched on that, a
  /// renamed device never found its gRPC service and every frame went
  /// through adb.
  #[test]
  fn the_avd_comes_from_the_folder_and_not_the_display_name() {
    let file = "port.serial=5554\navd.name=Pixel 10\n\
                avd.dir=/Users/u/Library/Application Support/emufleet/devices/emufleet_c451.avd\n\
                grpc.port=17554\n";
    assert_eq!(parse(file).expect("parsed").avd_name, "emufleet_c451");
    let windows = "port.serial=5554\navd.name=Pixel 10\n\
                   avd.dir=C:\\Users\\u\\emufleet\\devices\\emufleet_c451.avd\\\n\
                   grpc.port=17554\n";
    assert_eq!(parse(windows).expect("parsed").avd_name, "emufleet_c451");
  }

  #[test]
  fn a_file_without_grpc_gives_nothing_and_no_token_is_none() {
    assert_eq!(parse("port.serial=5554\navd.name=a\n"), None);
    let open = parse("port.serial=5554\navd.name=a\ngrpc.port=17554\n").expect("parsed");
    assert_eq!(open.endpoint.token, None);
  }

  #[test]
  fn the_token_never_reaches_debug_output() {
    let entry = parse(FILE).expect("parsed");
    let text = format!("{entry:?}");
    assert!(!text.contains("abc123"), "{text}");
  }

  #[test]
  fn the_newest_file_for_the_same_port_and_avd_wins() {
    let at = |secs: u64| SystemTime::UNIX_EPOCH + Duration::from_secs(secs);
    let entry = |port: u16, avd: &str, grpc: u16| Entry {
      console_port: port,
      avd_name: avd.to_string(),
      endpoint: Endpoint {
        port: grpc,
        token: None,
      },
    };
    let entries = vec![
      (at(10), entry(5554, "a", 1)),
      (at(30), entry(5554, "a", 2)),
      (at(40), entry(5554, "b", 3)),
      (at(50), entry(5556, "a", 4)),
    ];
    assert_eq!(pick(entries.clone(), 5554, "a").map(|e| e.port), Some(2));
    assert_eq!(pick(entries.clone(), 5554, "b").map(|e| e.port), Some(3));
    assert_eq!(pick(entries, 5558, "a"), None);
  }

  #[test]
  fn a_folder_is_read_for_pid_files_only() {
    let dir = tempfile::tempdir().expect("temp dir");
    std::fs::write(dir.path().join("pid_1.ini"), FILE).expect("write");
    std::fs::write(dir.path().join("other.ini"), FILE).expect("write");
    let entries = read_folder(dir.path());
    assert_eq!(entries.len(), 1);
    assert!(read_folder(&dir.path().join("missing")).is_empty());
  }
}
