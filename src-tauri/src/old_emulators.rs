//! What emulators of EmuFleet 0.3 and before left on the disk.
//!
//! It can be tens of GB, and a person may still want files out of it. So
//! nothing here goes by itself: Settings shows the size, and a person deletes
//! it. An emulator can also still run from before the update, without a
//! window and with nobody to stop it. Those are told to save and end.

use crate::disk::space::folder_size;
use crate::paths;
use crate::proc::{capture, stdout_of, user_command};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::ffi::OsString;
use std::fs;
use std::net::{Ipv4Addr, SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

/// In the data root: the emulators, the Android SDK, the home of its tools,
/// and the logs and settings of both.
const IN_DATA: [&str; 11] = [
  "devices",
  "sdk",
  "home",
  "emulator-logs",
  "folders",
  "network.json",
  "macros.json",
  "keymaps.json",
  "eco.json",
  "device-windows.json",
  "captures.json",
];
/// In the cache: downloads for the SDK.
const IN_CACHE: [&str; 2] = ["sdk-archives", "manifests"];
/// Emulators that ran had a server of their own at this port.
const ADB_PORT: &str = "5137";
const CALL_LIMIT: Duration = Duration::from_secs(10);
const LOOK_LIMIT: Duration = Duration::from_millis(300);
/// An emulator writes its memory to the disk before it ends.
const SAVE_LIMIT: Duration = Duration::from_secs(120);

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct OldEmulators {
  pub bytes: u64,
  /// The folder with the emulators, to show.
  pub folder: PathBuf,
}

/// An emulator, as the list of an older version has it.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
struct Emulator {
  avd_name: String,
  /// 0 when it did not run.
  port: u16,
}

#[derive(Debug, Clone)]
pub struct Leftovers {
  data: PathBuf,
  cache: PathBuf,
}

impl Leftovers {
  pub fn of_this_computer() -> Self {
    Self {
      data: paths::config_dir(),
      cache: paths::cache_dir(),
    }
  }

  fn files(&self) -> impl Iterator<Item = PathBuf> {
    let in_data = IN_DATA.iter().map(|name| self.data.join(name));
    in_data.chain(IN_CACHE.iter().map(|name| self.cache.join(name)))
  }

  /// What is there, or `None` when an emulator never was. It reads the whole
  /// folder, which takes a moment.
  pub fn find(&self) -> Option<OldEmulators> {
    let bytes = self.files().map(|path| size(&path)).sum();
    // Empty folders are no data.
    (bytes > 0).then(|| OldEmulators {
      bytes,
      folder: ["devices", "sdk"]
        .iter()
        .map(|name| self.data.join(name))
        .find(|folder| folder.is_dir())
        .unwrap_or_else(|| self.data.clone()),
    })
  }

  /// Delete all of it, for good. Emulators that run end first.
  pub fn delete(&self) -> Result<(), String> {
    if !self.stop() {
      return Err("An emulator is still saving. Try again in a minute.".to_string());
    }
    for path in self.files() {
      let Ok(meta) = fs::symlink_metadata(&path) else {
        continue;
      };
      let gone = if meta.is_dir() {
        fs::remove_dir_all(&path)
      } else {
        fs::remove_file(&path)
      };
      gone.map_err(|error| format!("{} could not be deleted: {error}", path.display()))?;
    }
    Ok(())
  }

  /// The emulators that answer now and that are in the list of EmuFleet.
  /// Another program can have an emulator at the same port, so each one says
  /// its name first.
  fn running(&self) -> Vec<Emulator> {
    let list = fs::read(self.data.join("devices").join("devices.json")).unwrap_or_default();
    read_list(&list)
      .into_iter()
      .filter(|emulator| listens(emulator.port))
      .filter(|emulator| {
        let mut ask = self.adb(emulator);
        ask.args(["emu", "avd", "name"]);
        let name = stdout_of(ask, CALL_LIMIT).unwrap_or_default();
        name.lines().next().map(str::trim) == Some(emulator.avd_name.as_str())
      })
      .collect()
  }

  /// `adb` of the old SDK, for one emulator.
  fn adb(&self, emulator: &Emulator) -> Command {
    let name = if cfg!(windows) { "adb.exe" } else { "adb" };
    let mut command = user_command(self.data.join("sdk").join("platform-tools").join(name));
    // The key and the password of the emulators are in this home.
    let home = OsString::from(self.data.join("home"));
    command
      .env("HOME", home)
      .env("ANDROID_ADB_SERVER_PORT", ADB_PORT)
      .env("ADB_MDNS", "0")
      .arg("-s")
      .arg(format!("emulator-{}", emulator.port));
    command
  }

  /// Tell every emulator to save and to end, and wait for that. False when
  /// one is still there.
  pub fn stop(&self) -> bool {
    let running = self.running();
    if running.is_empty() {
      return true;
    }
    for emulator in &running {
      let mut end = self.adb(emulator);
      end.args(["emu", "kill"]);
      match capture(end, CALL_LIMIT) {
        Ok(_) => log::info!("told an emulator of an earlier version to end"),
        Err(error) => log::warn!("an emulator of an earlier version did not listen: {error}"),
      }
    }
    let deadline = Instant::now() + SAVE_LIMIT;
    while running.iter().any(|emulator| listens(emulator.port)) {
      if Instant::now() > deadline {
        return false;
      }
      std::thread::sleep(Duration::from_secs(1));
    }
    // Their server has nothing to do any more.
    let mut server = self.adb(&running[0]);
    server.arg("kill-server");
    let _ = capture(server, CALL_LIMIT);
    true
  }
}

fn read_list(json: &[u8]) -> Vec<Emulator> {
  let all: HashMap<String, serde_json::Value> = serde_json::from_slice(json).unwrap_or_default();
  all
    .into_values()
    .filter_map(|emulator| serde_json::from_value::<Emulator>(emulator).ok())
    .filter(|emulator| emulator.port != 0)
    .collect()
}

fn listens(port: u16) -> bool {
  let address = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
  TcpStream::connect_timeout(&address, LOOK_LIMIT).is_ok()
}

fn size(path: &Path) -> u64 {
  match fs::symlink_metadata(path) {
    Ok(meta) if meta.is_dir() => folder_size(path),
    Ok(meta) => meta.len(),
    Err(_) => 0,
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  fn leftovers(root: &Path) -> Leftovers {
    Leftovers {
      data: root.join("data"),
      cache: root.join("cache"),
    }
  }

  fn write(path: PathBuf, text: &str) -> PathBuf {
    fs::create_dir_all(path.parent().expect("parent")).expect("folder");
    fs::write(&path, text).expect("write");
    path
  }

  #[test]
  fn only_what_emulators_had_is_counted_and_deleted() {
    let root = tempfile::tempdir().expect("root");
    let old = leftovers(root.path());
    assert_eq!(old.find(), None);
    fs::create_dir_all(old.data.join("devices")).expect("empty");
    assert_eq!(old.find(), None, "an empty folder is no data");

    let disk = write(
      old.data.join("devices").join("a.avd").join("disk.img"),
      "12345",
    );
    let tool = write(
      old.data.join("sdk").join("emulator").join("emulator"),
      "678",
    );
    let list = write(old.data.join("macros.json"), "90");
    let download = write(old.cache.join("sdk-archives").join("a.zip.part"), "1");
    let app = write(old.data.join("compat").join("library.json"), "{}");
    let places = write(old.data.join("saved-places.json"), "[]");
    let found = old.find().expect("there");
    assert_eq!(found.bytes, 11);
    assert_eq!(found.folder, old.data.join("devices"));

    old.delete().expect("delete");
    for path in [disk, tool, list, download] {
      assert!(!path.exists(), "{}", path.display());
    }
    assert!(app.exists() && places.exists());
    assert_eq!(old.find(), None);
  }

  #[test]
  fn only_emulators_that_ran_are_looked_for() {
    let list = serde_json::json!({
      "a": { "id": "a", "avd_name": "emufleet_a", "port": 5554, "status": "running" },
      "b": { "id": "b", "avd_name": "emufleet_b", "port": 0, "status": "stopped" },
      "c": { "id": "c" },
    });
    let found = read_list(list.to_string().as_bytes());
    assert_eq!(
      found,
      [Emulator {
        avd_name: "emufleet_a".into(),
        port: 5554,
      }]
    );
    assert_eq!(read_list(b"{ broken"), []);
  }
}
