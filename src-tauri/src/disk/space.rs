//! Bytes: free on a disk, used by a folder, and as text.

use crate::proc::{stdout_of, user_command};
use std::path::Path;
use std::time::Duration;

const LIMIT: Duration = Duration::from_secs(20);

/// The fourth column of the last record of `df -Pk`, in KB.
#[cfg(any(not(windows), test))]
fn df_available_kb(text: &str) -> Option<u64> {
  let records = text.lines().skip(1);
  records
    .filter_map(|line| {
      let fields: Vec<&str> = line.split_whitespace().collect();
      (fields.len() >= 6).then(|| fields[3].parse().ok())?
    })
    .last()
}

/// Free bytes on the disk of `path`, or `None` when nobody can tell. `path`
/// does not have to be there yet.
///
/// Another program is asked, because the standard library has no such call and
/// this crate has no `unsafe`.
pub fn free_space_bytes(path: &Path) -> Option<u64> {
  let there = path.ancestors().find(|folder| folder.exists())?;
  #[cfg(not(windows))]
  {
    let mut command = user_command("df");
    command.arg("-Pk").arg(there);
    let kb = df_available_kb(&stdout_of(command, LIMIT)?)?;
    Some(kb.saturating_mul(1024))
  }
  #[cfg(windows)]
  {
    let script = format!(
      "(Get-PSDrive -Name ((Get-Item -LiteralPath '{}').PSDrive.Name)).Free",
      there.display().to_string().replace('\'', "''")
    );
    let mut command = user_command("powershell");
    command.args(["-NoProfile", "-NonInteractive", "-Command", &script]);
    stdout_of(command, LIMIT)?.trim().parse().ok()
  }
}

/// Bytes of all files below a folder. Links are not followed.
pub fn folder_size(folder: &Path) -> u64 {
  let entries = std::fs::read_dir(folder).into_iter().flatten().flatten();
  entries
    .map(|entry| match entry.file_type() {
      Ok(kind) if kind.is_dir() => folder_size(&entry.path()),
      Ok(kind) if kind.is_file() => entry.metadata().map_or(0, |meta| meta.len()),
      _ => 0,
    })
    .sum()
}

/// A count of bytes for a person.
pub fn format_bytes(bytes: u64) -> String {
  const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
  let mut value = bytes as f64;
  let mut unit = 0;
  while value >= 1024.0 && unit + 1 < UNITS.len() {
    value /= 1024.0;
    unit += 1;
  }
  if unit == 0 {
    format!("{bytes} {}", UNITS[0])
  } else {
    format!("{value:.1} {}", UNITS[unit])
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn the_free_space_of_df_is_in_the_fourth_column() {
    let text = "Filesystem   1024-blocks       Used  Available Capacity  Mounted on\n\
                /dev/disk6s1  4000581936 1939790144 2060309264    49%    /Volumes/Media\n";
    assert_eq!(df_available_kb(text), Some(2_060_309_264));
    for junk in ["", "header only\n", "header\nnot enough fields\n"] {
      assert_eq!(df_available_kb(junk), None, "{junk:?}");
    }
  }

  #[test]
  fn a_folder_that_is_not_there_yet_has_the_disk_of_its_parent() {
    let folder = tempfile::tempdir().expect("folder");
    let free = free_space_bytes(&folder.path().join("a").join("b"));
    assert!(free.is_some_and(|free| free > 0), "{free:?}");
  }

  #[test]
  fn the_size_of_a_folder_is_that_of_all_its_files() {
    let folder = tempfile::tempdir().expect("folder");
    std::fs::create_dir_all(folder.path().join("a")).expect("make");
    std::fs::write(folder.path().join("a").join("x"), "12345").expect("write");
    std::fs::write(folder.path().join("y"), "678").expect("write");
    assert_eq!(folder_size(folder.path()), 8);
    assert_eq!(folder_size(&folder.path().join("gone")), 0);
  }

  #[test]
  fn bytes_are_readable() {
    assert_eq!(format_bytes(512), "512 B");
    assert_eq!(format_bytes(1024), "1.0 KB");
    assert_eq!(format_bytes(1_610_393_229), "1.5 GB");
  }
}
