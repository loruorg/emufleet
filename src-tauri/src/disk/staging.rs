//! Folders for a moment, below the cache of EmuFleet.

use crate::paths;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Once;

/// A folder that removes itself with everything in it.
#[derive(Debug)]
pub struct Staging {
  pub path: PathBuf,
}

fn root() -> PathBuf {
  paths::cache_dir().join("apk-staging")
}

/// Remove the folders of an earlier run that was killed. One can have
/// gigabytes. It runs once, before this process has a folder of its own.
pub fn sweep_stale_staging() {
  static SWEPT: Once = Once::new();
  SWEPT.call_once(|| sweep(&root()));
}

fn sweep(root: &Path) {
  for entry in std::fs::read_dir(root).into_iter().flatten().flatten() {
    let path = entry.path();
    if let Err(e) = std::fs::remove_dir_all(&path) {
      log::warn!("could not remove {}: {e}", path.display());
    }
  }
}

impl Staging {
  pub fn create() -> io::Result<Self> {
    // Not in tests: they share the cache with an app that runs.
    #[cfg(not(test))]
    sweep_stale_staging();
    let path = root().join(uuid::Uuid::new_v4().to_string());
    std::fs::create_dir_all(&path)?;
    Ok(Self { path })
  }
}

impl Drop for Staging {
  fn drop(&mut self) {
    let _ = std::fs::remove_dir_all(&self.path);
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn a_folder_goes_with_its_owner_and_a_cleanup_takes_the_rest() {
    let staging = Staging::create().expect("create");
    let path = staging.path.clone();
    std::fs::write(path.join("a"), "x").expect("write");
    drop(staging);
    assert!(!path.exists());

    let root = tempfile::tempdir().expect("root");
    std::fs::create_dir_all(root.path().join("old").join("in")).expect("old");
    sweep(root.path());
    assert!(!root.path().join("old").exists());
  }
}
