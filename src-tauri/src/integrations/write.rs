//! Replace a config file in one step.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

/// The file a write lands in. A config kept in a dotfiles folder and linked
/// into place stays linked: the write goes to the link's target.
fn real_path(path: &Path) -> PathBuf {
  let linked = fs::symlink_metadata(path).is_ok_and(|meta| meta.file_type().is_symlink());
  if linked {
    fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
  } else {
    path.to_path_buf()
  }
}

/// Write `text` to `path` through a temporary file beside it and a rename, so
/// a crash never leaves half a file. Missing folders are created.
///
/// On unix, a file that holds the token (`secret`) is owner-only (0600) from
/// its first byte. Any other file keeps the permission bits it had, and a new
/// one gets 0644.
pub fn write_atomic(path: &Path, text: &str, secret: bool) -> Result<(), String> {
  let path = real_path(path);
  let fail = |e: std::io::Error| format!("Could not write {}: {e}", path.display());
  let dir = path
    .parent()
    .ok_or_else(|| format!("{} has no parent folder.", path.display()))?;
  fs::create_dir_all(dir).map_err(fail)?;
  let name = path
    .file_name()
    .and_then(|name| name.to_str())
    .ok_or_else(|| format!("{} has no file name.", path.display()))?;
  let tmp = dir.join(format!(".{name}.emufleet-tmp"));
  let _ = fs::remove_file(&tmp);

  let existing = fs::metadata(&path).ok();
  let mut options = fs::OpenOptions::new();
  options.write(true).create_new(true);
  #[cfg(unix)]
  {
    use std::os::unix::fs::OpenOptionsExt;
    options.mode(0o600);
  }
  let written = options.open(&tmp).and_then(|mut file| {
    file.write_all(text.as_bytes())?;
    file.sync_all()
  });
  if let Err(e) = written {
    let _ = fs::remove_file(&tmp);
    return Err(fail(e));
  }

  #[cfg(unix)]
  {
    use std::os::unix::fs::PermissionsExt;
    let mode = match &existing {
      Some(meta) if secret => (meta.permissions().mode() & 0o700) | 0o600,
      Some(meta) => meta.permissions().mode(),
      None if secret => 0o600,
      None => 0o644,
    };
    if let Err(e) = fs::set_permissions(&tmp, fs::Permissions::from_mode(mode)) {
      let _ = fs::remove_file(&tmp);
      return Err(fail(e));
    }
  }
  #[cfg(not(unix))]
  let _ = (secret, existing);

  if let Err(e) = fs::rename(&tmp, &path) {
    let _ = fs::remove_file(&tmp);
    return Err(fail(e));
  }
  Ok(())
}

/// Copy the file at `path`, if any, to `<name>.emufleet-backup` beside it,
/// over the backup of the last write: one copy of the file as it was before
/// EmuFleet last changed it. The backup keeps the file's permission bits,
/// and is owner-only when the file holds a token.
pub fn keep_backup(path: &Path, secret: bool) -> Result<(), String> {
  let path = real_path(path);
  let Ok(meta) = fs::metadata(&path) else {
    return Ok(());
  };
  if !meta.is_file() {
    return Ok(());
  }
  let text = fs::read(&path).map_err(|e| format!("Could not read {}: {e}", path.display()))?;
  #[cfg(unix)]
  let mode = {
    use std::os::unix::fs::PermissionsExt;
    let mode = meta.permissions().mode() & 0o777;
    if secret { mode & 0o700 | 0o600 } else { mode }
  };
  #[cfg(not(unix))]
  let mode = {
    let _ = secret;
    0
  };
  write_bytes_private(&backup_path(&path), &text, mode)
    .map_err(|e| format!("Could not back up {}: {e}", path.display()))
}

/// The backup of `path`.
pub fn backup_path(path: &Path) -> PathBuf {
  let mut name = path.file_name().unwrap_or_default().to_os_string();
  name.push(".emufleet-backup");
  path.with_file_name(name)
}

/// Write a new file with `mode` (unix) from its first byte.
fn write_bytes_private(path: &Path, bytes: &[u8], mode: u32) -> std::io::Result<()> {
  let _ = fs::remove_file(path);
  let mut options = fs::OpenOptions::new();
  options.write(true).create_new(true);
  #[cfg(unix)]
  {
    use std::os::unix::fs::OpenOptionsExt;
    options.mode(mode);
  }
  #[cfg(not(unix))]
  let _ = mode;
  let mut file = options.open(path)?;
  file.write_all(bytes)?;
  file.sync_all()
}

/// Make a folder owner-only (0700) on unix, for a client that requires it.
pub fn restrict_dir(dir: &Path) -> Result<(), String> {
  #[cfg(unix)]
  {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(dir, fs::Permissions::from_mode(0o700))
      .map_err(|e| format!("Could not restrict {}: {e}", dir.display()))?;
  }
  #[cfg(not(unix))]
  let _ = dir;
  Ok(())
}
