//! Put a folder in place in one step, and clean up after a kill.

use std::fs;
use std::path::{Path, PathBuf};

/// The two kinds of sibling that an install makes beside its target.
const STAGING: &str = "staging";
const PREVIOUS: &str = "previous";

/// A unique sibling of `target`, used for staging and backup directories.
/// Sibling rather than temp-dir so the final rename is same-filesystem and
/// therefore atomic.
pub fn unique_sibling(target: &Path, role: &str) -> PathBuf {
  let leaf = target
    .file_name()
    .map(|n| n.to_string_lossy().into_owned())
    .unwrap_or_else(|| "package".to_string());
  let stamp = std::time::SystemTime::now()
    .duration_since(std::time::UNIX_EPOCH)
    .map(|d| d.as_nanos())
    .unwrap_or(0);
  let parent = target.parent().map_or_else(PathBuf::new, Path::to_path_buf);
  parent.join(format!(".{leaf}.{role}-{}-{stamp}", std::process::id()))
}

/// A sibling name split into `(leaf, role, pid)`. `None` for anything else.
fn parse_sibling(name: &str) -> Option<(&str, &str, u32)> {
  let rest = name.strip_prefix('.')?;
  let (rest, stamp) = rest.rsplit_once('-')?;
  let (rest, pid) = rest.rsplit_once('-')?;
  let (leaf, role) = rest.rsplit_once('.')?;
  if leaf.is_empty() || !stamp.bytes().all(|b| b.is_ascii_digit()) {
    return None;
  }
  if role != STAGING && role != PREVIOUS {
    return None;
  }
  Some((leaf, role, pid.parse().ok()?))
}

/// Clean up what killed installs left in `parent`.
///
/// Staging directories of other processes are removed. A backup is put back
/// when its install is missing, else removed. Entries of this process are left
/// alone: an install of this process may be using them.
pub fn sweep_dir(parent: &Path) {
  let Ok(entries) = fs::read_dir(parent) else {
    return;
  };
  let own = std::process::id();
  let mut stale: Vec<(String, String, PathBuf)> = Vec::new();
  for entry in entries.flatten() {
    let name = entry.file_name().to_string_lossy().into_owned();
    let Some((leaf, role, pid)) = parse_sibling(&name) else {
      continue;
    };
    if pid == own {
      continue;
    }
    stale.push((leaf.to_string(), role.to_string(), entry.path()));
  }
  // Backups first, so a missing install comes back before its staging goes.
  stale.sort_by_key(|entry| entry.1 != PREVIOUS);
  for (leaf, role, path) in stale {
    let target = parent.join(&leaf);
    if role == PREVIOUS && !target.exists() {
      match fs::rename(&path, &target) {
        Ok(()) => log::info!("restored {} from an interrupted install", target.display()),
        Err(error) => log::warn!("could not restore {}: {error}", target.display()),
      }
      continue;
    }
    if let Err(error) = fs::remove_dir_all(&path) {
      log::warn!("could not remove {}: {error}", path.display());
    }
  }
}

/// Move `payload` onto `target`, keeping any existing install intact until the
/// move succeeds. If the swap fails, such as on Windows while a program in the
/// folder runs, the previous install is put back.
pub fn swap_into_place(payload: &Path, target: &Path) -> Result<(), String> {
  let parent = target
    .parent()
    .ok_or_else(|| format!("no parent directory for {}", target.display()))?;
  fs::create_dir_all(parent).map_err(|e| format!("mkdir {}: {e}", parent.display()))?;

  let had_existing = target.exists();
  let backup = unique_sibling(target, PREVIOUS);
  if had_existing {
    fs::rename(target, &backup).map_err(|e| format!("cannot replace {}: {e}", target.display()))?;
  }

  match fs::rename(payload, target) {
    Ok(()) => {
      if had_existing && let Err(error) = fs::remove_dir_all(&backup) {
        // The install itself succeeded; a leftover backup is removed by the
        // next sweep.
        log::warn!(
          "installed {} but could not remove {}: {error}",
          target.display(),
          backup.display()
        );
      }
      Ok(())
    }
    Err(error) => {
      if had_existing {
        match fs::rename(&backup, target) {
          Ok(()) => log::info!("restored previous install at {}", target.display()),
          Err(restore_error) => {
            return Err(format!(
              "install of {} failed ({error}) AND the previous install could not be restored \
               ({restore_error}); it is still at {}",
              target.display(),
              backup.display()
            ));
          }
        }
      }
      Err(format!("install {}: {error}", target.display()))
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use tempfile::TempDir;

  #[test]
  fn a_sibling_is_in_the_same_folder_and_its_name_can_be_read() {
    let target = Path::new("/data/program/1.2");
    let sibling = unique_sibling(target, STAGING);
    assert_eq!(sibling.parent(), target.parent());
    let name = sibling.file_name().expect("name").to_string_lossy();
    assert_eq!(
      parse_sibling(&name),
      Some(("1.2", STAGING, std::process::id()))
    );
    for other in ["1.2", ".hidden", ".1.2.staging-x-1", ".1.2.other-1-1"] {
      assert_eq!(parse_sibling(other), None, "{other}");
    }
  }

  #[test]
  fn a_swap_replaces_the_folder_whole() {
    let root = TempDir::new().expect("root");
    let (new, target) = (root.path().join("new"), root.path().join("in").join("1"));
    for text in ["one", "two"] {
      fs::create_dir_all(&new).expect("new");
      fs::write(new.join("file"), text).expect("write");
      swap_into_place(&new, &target).expect("swap");
      assert_eq!(fs::read_to_string(target.join("file")).expect("read"), text);
    }
    assert_eq!(
      fs::read_dir(root.path().join("in")).expect("list").count(),
      1
    );
  }

  #[test]
  fn a_swap_that_fails_keeps_the_old_folder() {
    let root = TempDir::new().expect("root");
    let target = root.path().join("1");
    fs::create_dir_all(&target).expect("target");
    fs::write(target.join("keep"), "old").expect("write");
    assert!(swap_into_place(&root.path().join("gone"), &target).is_err());
    assert_eq!(
      fs::read_to_string(target.join("keep")).expect("read"),
      "old"
    );
  }

  #[test]
  fn a_cleanup_brings_a_lost_folder_back_and_removes_half_ones() {
    let root = TempDir::new().expect("root");
    let folder = |name: &str| {
      let path = root.path().join(name);
      fs::create_dir_all(&path).expect("folder");
      path
    };
    fs::write(folder(".lost.previous-1-100").join("file"), "whole").expect("write");
    let half = folder(".lost.staging-1-101");
    folder("there");
    let old = folder(".there.previous-1-100");
    let own = unique_sibling(&root.path().join("there"), STAGING);
    fs::create_dir_all(&own).expect("own");

    sweep_dir(root.path());

    let back = root.path().join("lost").join("file");
    assert_eq!(fs::read_to_string(back).expect("read"), "whole");
    assert!(!half.exists() && !old.exists());
    assert!(own.exists(), "an install of this process can be using it");
  }
}
