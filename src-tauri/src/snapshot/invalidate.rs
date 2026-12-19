//! What a hardware edit or a disk resize does to snapshots.
//!
//! A snapshot holds the RAM and device state of one hardware config and one
//! disk. After either one changes, the snapshot cannot load, and a boot policy
//! that names it fails at start. `qemu-img resize` also refuses an overlay
//! that holds internal snapshots, with a raw error.
//!
//! The Quick Boot snapshot is a cache that the emulator writes again at each
//! exit, so it is removed. Named snapshots are the user's data, so the change
//! is refused and the refusal names them.

use super::{QUICKBOOT_SNAPSHOT, qcow2::DiskTable, store};
use std::path::Path;

/// The named snapshots of an AVD, sorted. Quick Boot and staging directories
/// are not named snapshots.
pub fn named_snapshots(avd_dir: &Path) -> Vec<String> {
  store::list_on_disk(avd_dir)
    .unwrap_or_default()
    .into_iter()
    .map(|snapshot| snapshot.name)
    .filter(|name| name != QUICKBOOT_SNAPSHOT)
    .collect()
}

/// The refusal for a change while named snapshots exist. Pure.
pub fn refusal(named: &[String], change: &str) -> Option<String> {
  if named.is_empty() {
    return None;
  }
  let list = named
    .iter()
    .map(|name| format!("\"{name}\""))
    .collect::<Vec<_>>()
    .join(", ");
  Some(format!(
    "A snapshot cannot load after you {change}. Delete these snapshots first: {list}."
  ))
}

/// Make a stopped AVD ready for a hardware or disk change.
///
/// Refuses while named snapshots exist. Otherwise removes the Quick Boot
/// snapshot and every disk part that has no directory, and returns what it
/// removed. `qemu_img` is `None` when there is no SDK; then only the
/// directory goes, and the overlays keep their table.
pub fn clear_for_change(
  avd_dir: &Path,
  qemu_img: Option<&Path>,
  change: &str,
) -> Result<Vec<String>, String> {
  if let Some(message) = refusal(&named_snapshots(avd_dir), change) {
    return Err(message);
  }
  let mut removed = Vec::new();
  if store::snapshots_dir(avd_dir)
    .join(QUICKBOOT_SNAPSHOT)
    .is_dir()
  {
    store::delete_on_disk(avd_dir, QUICKBOOT_SNAPSHOT).map_err(|e| e.message)?;
    removed.push(format!("snapshots/{QUICKBOOT_SNAPSHOT}"));
  }
  let Some(qemu_img) = qemu_img else {
    return Ok(removed);
  };
  let table = DiskTable::read(qemu_img, avd_dir).map_err(|e| e.message)?;
  for name in table.names().keys() {
    table.delete(qemu_img, name).map_err(|e| e.message)?;
    removed.push(format!("disk snapshot {name}"));
  }
  Ok(removed)
}

#[cfg(test)]
mod tests {
  use super::{clear_for_change, named_snapshots, refusal};

  fn avd_with(snapshots: &[&str]) -> tempfile::TempDir {
    let temp = tempfile::tempdir().expect("tempdir");
    for name in snapshots {
      let dir = temp.path().join("snapshots").join(name);
      std::fs::create_dir_all(&dir).expect("mkdir");
      std::fs::write(dir.join("ram.bin"), b"ram").expect("ram");
    }
    temp
  }

  #[test]
  fn quick_boot_and_staging_are_not_named_snapshots() {
    let temp = avd_with(&["default_boot", "signed-in", ".incoming-x"]);
    assert_eq!(named_snapshots(temp.path()), vec!["signed-in".to_string()]);
  }

  #[test]
  fn the_refusal_names_every_snapshot_and_the_change() {
    let message =
      refusal(&["a".to_string(), "b".to_string()], "change its hardware").expect("refused");
    assert!(message.contains("\"a\", \"b\""), "{message}");
    assert!(message.contains("change its hardware"), "{message}");
    assert_eq!(refusal(&[], "x"), None);
  }

  #[test]
  fn a_named_snapshot_blocks_the_change_and_nothing_is_removed() {
    let temp = avd_with(&["default_boot", "signed-in"]);
    let error = clear_for_change(temp.path(), None, "resize its disk").expect_err("refused");
    assert!(error.contains("signed-in"), "{error}");
    assert!(temp.path().join("snapshots/default_boot").is_dir());
  }

  #[test]
  fn the_quick_boot_snapshot_is_removed_before_the_change() {
    let temp = avd_with(&["default_boot"]);
    let removed = clear_for_change(temp.path(), None, "resize its disk").expect("cleared");
    assert_eq!(removed, vec!["snapshots/default_boot".to_string()]);
    assert!(!temp.path().join("snapshots/default_boot").exists());
  }
}
