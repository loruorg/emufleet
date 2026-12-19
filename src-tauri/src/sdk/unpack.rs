//! Unpack an archive and swap it into place.
//!
//! * The live install is never destroyed on failure. Extraction lands in a
//!   sibling staging directory and is swapped into place only once it is
//!   complete. If the swap fails, the previous install is put back.
//! * Unpacking reports its bytes and stops at the next file block when the
//!   install is cancelled. A system image writes about 4 GB here.
//! * A process killed during an unpack leaves a staging or backup directory.
//!   [`sweep`] removes it, and puts a backup back when the install it replaced
//!   is gone.
//! * Symbolic links in an archive stay symbolic links on unix, when they point
//!   inside the package.

use crate::sdk::installer::{CANCELLED, CancellationToken};
use crate::sdk::throttle::Throttle;
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

/// The two kinds of sibling an install makes beside its target.
const STAGING: &str = "staging";
const PREVIOUS: &str = "previous";

/// Receives `(bytes written, bytes in the archive)` while an archive unpacks.
pub type Progress<'a> = &'a mut dyn FnMut(u64, u64);

/// A unique sibling of `target`, used for staging and backup directories.
/// Sibling rather than temp-dir so the final rename is same-filesystem and
/// therefore atomic.
pub(crate) fn unique_sibling(target: &Path, role: &str) -> PathBuf {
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

/// True for a directory entry that is never a package: staging, backups and
/// other hidden entries.
pub fn is_hidden(name: &str) -> bool {
  name.starts_with('.')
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

/// Sweep every place an install can land under `sdk_root`.
pub fn sweep(sdk_root: &Path) {
  sweep_dir(sdk_root);
  let Ok(levels) = fs::read_dir(sdk_root.join("system-images")) else {
    return;
  };
  for level in levels.flatten() {
    let Ok(tags) = fs::read_dir(level.path()) else {
      continue;
    };
    for tag in tags.flatten() {
      if tag.path().is_dir() {
        sweep_dir(&tag.path());
      }
    }
  }
}

/// The path a symbolic link resolves to, if it stays inside `root`. Only
/// unix restores links; Windows writes a link entry as a plain file.
#[cfg(any(unix, test))]
fn link_inside(root: &Path, link: &Path, target: &str) -> Option<PathBuf> {
  let target = Path::new(target);
  if target.is_absolute() {
    return None;
  }
  use std::path::Component;
  let mut resolved = link.parent()?.to_path_buf();
  for part in target.components() {
    match part {
      Component::Normal(name) => resolved.push(name),
      Component::CurDir => {}
      Component::ParentDir => {
        if !resolved.pop() {
          return None;
        }
      }
      Component::RootDir | Component::Prefix(_) => return None,
    }
  }
  resolved.starts_with(root).then_some(resolved)
}

/// Copy one entry, checking for cancellation between blocks.
fn copy_entry(
  entry: &mut impl Read,
  output: &mut impl Write,
  cancel: &CancellationToken,
  mut on_block: impl FnMut(u64),
) -> Result<(), String> {
  let mut buffer = vec![0u8; 1024 * 1024];
  loop {
    if cancel.is_cancelled() {
      return Err(CANCELLED.to_string());
    }
    let read = entry.read(&mut buffer).map_err(|e| format!("read: {e}"))?;
    if read == 0 {
      return Ok(());
    }
    output
      .write_all(&buffer[..read])
      .map_err(|e| format!("write: {e}"))?;
    on_block(read as u64);
  }
}

/// Unpack `zip_path` under `dest_parent`.
pub fn extract_zip(
  zip_path: &Path,
  dest_parent: &Path,
  cancel: &CancellationToken,
  progress: Progress<'_>,
) -> Result<(), String> {
  fs::create_dir_all(dest_parent).map_err(|e| format!("mkdir {}: {e}", dest_parent.display()))?;
  let file = fs::File::open(zip_path).map_err(|e| format!("open zip: {e}"))?;
  let mut archive = zip::ZipArchive::new(file).map_err(|e| format!("open zip: {e}"))?;

  let mut total = 0u64;
  for i in 0..archive.len() {
    let entry = archive
      .by_index_raw(i)
      .map_err(|e| format!("zip entry: {e}"))?;
    if !entry.is_dir() {
      total = total.saturating_add(entry.size());
    }
  }
  let mut written = 0u64;
  let mut throttle = Throttle::default();
  progress(0, total);

  for i in 0..archive.len() {
    if cancel.is_cancelled() {
      return Err(CANCELLED.to_string());
    }
    let mut entry = archive.by_index(i).map_err(|e| format!("zip entry: {e}"))?;
    let outpath = match entry.enclosed_name() {
      Some(p) => dest_parent.join(p),
      None => continue,
    };
    if entry.is_dir() {
      fs::create_dir_all(&outpath).map_err(|e| format!("create dir: {e}"))?;
      continue;
    }
    if let Some(parent) = outpath.parent() {
      fs::create_dir_all(parent).map_err(|e| format!("create parent: {e}"))?;
    }

    #[cfg(unix)]
    if entry.is_symlink() {
      let mut target = String::new();
      entry
        .read_to_string(&mut target)
        .map_err(|e| format!("read link {}: {e}", outpath.display()))?;
      written = written.saturating_add(entry.size());
      if link_inside(dest_parent, &outpath, &target).is_some() {
        let _ = fs::remove_file(&outpath);
        std::os::unix::fs::symlink(&target, &outpath)
          .map_err(|e| format!("link {}: {e}", outpath.display()))?;
        continue;
      }
      return Err(format!(
        "{} links outside the package ({target})",
        outpath.display()
      ));
    }

    let mut output =
      fs::File::create(&outpath).map_err(|e| format!("create {}: {e}", outpath.display()))?;
    copy_entry(&mut entry, &mut output, cancel, |block| {
      written = written.saturating_add(block);
      if throttle.due() {
        progress(written, total);
      }
    })
    .map_err(|e| {
      if e == CANCELLED {
        e
      } else {
        format!("extract {}: {e}", outpath.display())
      }
    })?;
    output
      .flush()
      .map_err(|e| format!("flush {}: {e}", outpath.display()))?;

    #[cfg(unix)]
    {
      use std::os::unix::fs::PermissionsExt;
      if let Some(mode) = entry.unix_mode() {
        let mut perm = fs::metadata(&outpath)
          .map_err(|e| format!("stat entry: {e}"))?
          .permissions();
        perm.set_mode(mode & 0o7777);
        fs::set_permissions(&outpath, perm).map_err(|e| format!("chmod entry: {e}"))?;
      }
    }
  }
  progress(total, total);
  Ok(())
}

/// The directory inside `staging` that holds the payload.
///
/// Repository archives wrap their contents in one top-level directory named
/// after the package leaf (`platform-tools/`, `emulator/`, `arm64-v8a/`). When
/// that is what we find, it *is* the payload; a flat archive makes `staging`
/// itself the payload.
pub(crate) fn payload_root(staging: &Path) -> Result<PathBuf, String> {
  let mut dirs = Vec::new();
  let mut files = 0usize;
  for entry in
    fs::read_dir(staging).map_err(|e| format!("read staging {}: {e}", staging.display()))?
  {
    let entry = entry.map_err(|e| format!("read staging entry: {e}"))?;
    if entry.path().is_dir() {
      dirs.push(entry.path());
    } else {
      files += 1;
    }
  }
  if dirs.len() == 1 && files == 0 {
    return Ok(dirs.remove(0));
  }
  if dirs.is_empty() && files == 0 {
    return Err(format!(
      "archive extracted to nothing at {}",
      staging.display()
    ));
  }
  Ok(staging.to_path_buf())
}

/// Move `payload` onto `target`, keeping any existing install intact until the
/// move succeeds. If the swap fails (on Windows a running `adb.exe` or
/// `emulator.exe` holds handles inside the directory), the previous install is
/// put back.
pub(crate) fn swap_into_place(payload: &Path, target: &Path) -> Result<(), String> {
  let parent = target
    .parent()
    .ok_or_else(|| format!("no parent directory for {}", target.display()))?;
  fs::create_dir_all(parent).map_err(|e| format!("mkdir {}: {e}", parent.display()))?;

  let had_existing = target.exists();
  let backup = unique_sibling(target, PREVIOUS);
  if had_existing {
    fs::rename(target, &backup).map_err(|e| {
      format!(
        "cannot replace {}: {e}. Close any running emulator or adb using it and try again.",
        target.display()
      )
    })?;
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

/// Unpack `zip` and swap it onto `target` atomically.
pub fn extract_and_swap(
  zip: &Path,
  target: &Path,
  cancel: &CancellationToken,
  progress: Progress<'_>,
) -> Result<(), String> {
  if let Some(parent) = target.parent() {
    sweep_dir(parent);
  }
  let staging = unique_sibling(target, STAGING);
  let result = extract_zip(zip, &staging, cancel, progress).and_then(|()| {
    let payload = payload_root(&staging)?;
    swap_into_place(&payload, target)
  });

  // Whatever happened, do not leave staging behind.
  if staging.exists()
    && let Err(error) = fs::remove_dir_all(&staging)
  {
    log::warn!("could not clean staging {}: {error}", staging.display());
  }
  result
}

#[cfg(test)]
pub(crate) mod tests {
  use super::*;
  use tempfile::TempDir;

  pub(crate) fn make_fake_zip(parent: &Path, top_dir: &str, files: &[(&str, &[u8])]) -> PathBuf {
    let zip_path = parent.join(format!("{top_dir}.zip"));
    let file = fs::File::create(&zip_path).expect("create zip");
    let mut writer = zip::ZipWriter::new(file);
    let opts: zip::write::SimpleFileOptions =
      zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    writer
      .add_directory(format!("{top_dir}/"), opts)
      .expect("add dir");
    for (name, data) in files {
      writer
        .start_file(format!("{top_dir}/{name}"), opts)
        .expect("start file");
      writer.write_all(data).expect("write data");
    }
    writer.finish().expect("finish");
    zip_path
  }

  fn make_flat_zip(parent: &Path, files: &[(&str, &[u8])]) -> PathBuf {
    let zip_path = parent.join("flat.zip");
    let file = fs::File::create(&zip_path).expect("create zip");
    let mut writer = zip::ZipWriter::new(file);
    let opts: zip::write::SimpleFileOptions =
      zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    for (name, data) in files {
      writer.start_file(*name, opts).expect("start file");
      writer.write_all(data).expect("write data");
    }
    writer.finish().expect("finish");
    zip_path
  }

  fn quiet() -> impl FnMut(u64, u64) {
    |_, _| {}
  }

  fn unpack(zip: &Path, dest: &Path) -> Result<(), String> {
    extract_zip(zip, dest, &CancellationToken::new(), &mut quiet())
  }

  fn install(zip: &Path, target: &Path) -> Result<(), String> {
    extract_and_swap(zip, target, &CancellationToken::new(), &mut quiet())
  }

  #[test]
  fn unique_sibling_stays_in_the_same_directory() {
    let target = Path::new("/emufleet/sdk/system-images/android-34/google_apis/arm64-v8a");
    let staging = unique_sibling(target, STAGING);
    assert_eq!(staging.parent(), target.parent());
    assert_ne!(staging, target);
    let name = staging.file_name().expect("name").to_string_lossy();
    assert!(name.starts_with(".arm64-v8a.staging-"));
    let (leaf, role, pid) = parse_sibling(&name).expect("parsed");
    assert_eq!(
      (leaf, role, pid),
      ("arm64-v8a", STAGING, std::process::id())
    );
  }

  #[test]
  fn sibling_names_parse_only_in_their_own_form() {
    assert_eq!(
      parse_sibling(".platform-tools.previous-42-1700"),
      Some(("platform-tools", PREVIOUS, 42))
    );
    assert_eq!(parse_sibling(".DS_Store"), None);
    assert_eq!(parse_sibling("arm64-v8a"), None);
    assert_eq!(parse_sibling(".arm64-v8a.other-42-1700"), None);
  }

  #[test]
  fn extract_zip_recreates_top_level_dir_under_parent() {
    let dir = TempDir::new().expect("tempdir");
    let zip = make_fake_zip(
      dir.path(),
      "arm64-v8a",
      &[("system.img", b"stub-image"), ("build.prop", b"k=v")],
    );
    let dest_parent = dir.path().join("out");
    unpack(&zip, &dest_parent).expect("extract ok");
    let target = dest_parent.join("arm64-v8a");
    assert!(target.join("system.img").exists());
    assert!(target.join("build.prop").exists());
  }

  #[test]
  fn extract_zip_reports_its_bytes_to_the_end() {
    let dir = TempDir::new().expect("tempdir");
    let zip = make_fake_zip(dir.path(), "emulator", &[("a", b"12345"), ("b", b"678")]);
    let mut seen = Vec::new();
    extract_zip(
      &zip,
      &dir.path().join("out"),
      &CancellationToken::new(),
      &mut |done, total| seen.push((done, total)),
    )
    .expect("extract");
    assert_eq!(seen.first(), Some(&(0, 8)));
    assert_eq!(seen.last(), Some(&(8, 8)));
  }

  #[test]
  fn a_cancelled_unpack_stops_and_keeps_the_old_install() {
    let dir = TempDir::new().expect("tempdir");
    let target = dir.path().join("sdk/emulator");
    fs::create_dir_all(&target).expect("mkdir");
    fs::write(target.join("keep"), b"old").expect("write");
    let zip = make_fake_zip(dir.path(), "emulator", &[("keep", b"new")]);
    let cancel = CancellationToken::new();
    cancel.cancel();
    let error = extract_and_swap(&zip, &target, &cancel, &mut quiet()).expect_err("cancelled");
    assert_eq!(error, CANCELLED);
    assert_eq!(fs::read(target.join("keep")).expect("read"), b"old");
    let hidden = fs::read_dir(dir.path().join("sdk"))
      .expect("read")
      .flatten()
      .filter(|e| is_hidden(&e.file_name().to_string_lossy()))
      .count();
    assert_eq!(hidden, 0, "a cancelled unpack leaves no staging");
  }

  #[cfg(unix)]
  #[test]
  fn a_symlink_inside_the_package_stays_a_symlink() {
    let dir = TempDir::new().expect("tempdir");
    let zip_path = dir.path().join("links.zip");
    let mut writer = zip::ZipWriter::new(fs::File::create(&zip_path).expect("zip"));
    let opts: zip::write::SimpleFileOptions =
      zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    writer.add_directory("emulator/lib/", opts).expect("dir");
    writer
      .start_file("emulator/lib/libreal.so.1", opts)
      .expect("file");
    writer.write_all(b"real").expect("write");
    writer
      .add_symlink("emulator/lib/libreal.so", "libreal.so.1", opts)
      .expect("link");
    writer
      .add_symlink("emulator/escape", "../../outside", opts)
      .expect("link");
    writer.finish().expect("finish");

    let error = unpack(&zip_path, &dir.path().join("out")).expect_err("escape refused");
    assert!(error.contains("outside the package"), "{error}");

    let zip_path = dir.path().join("inside.zip");
    let mut writer = zip::ZipWriter::new(fs::File::create(&zip_path).expect("zip"));
    writer.add_directory("emulator/lib/", opts).expect("dir");
    writer
      .start_file("emulator/lib/libreal.so.1", opts)
      .expect("file");
    writer.write_all(b"real").expect("write");
    writer
      .add_symlink("emulator/lib/libreal.so", "libreal.so.1", opts)
      .expect("link");
    writer.finish().expect("finish");
    let out = dir.path().join("out2");
    unpack(&zip_path, &out).expect("extract");
    let link = out.join("emulator/lib/libreal.so");
    assert!(
      fs::symlink_metadata(&link)
        .expect("meta")
        .file_type()
        .is_symlink()
    );
    assert_eq!(fs::read(&link).expect("read through"), b"real");
  }

  #[test]
  fn links_resolve_only_inside_the_root() {
    let root = Path::new("/sdk/staging");
    let link = Path::new("/sdk/staging/emulator/lib/a.so");
    assert!(link_inside(root, link, "a.so.1").is_some());
    assert!(link_inside(root, link, "../bin/x").is_some());
    assert!(link_inside(root, link, "../../../etc/passwd").is_none());
    assert!(link_inside(root, link, "/etc/passwd").is_none());
  }

  #[test]
  fn payload_root_unwraps_a_single_top_level_directory() {
    let dir = TempDir::new().expect("tempdir");
    let staging = dir.path().join("staging");
    let inner = staging.join("arm64-v8a");
    fs::create_dir_all(&inner).expect("mkdir");
    fs::write(inner.join("system.img"), b"x").expect("write");
    assert_eq!(payload_root(&staging).expect("root"), inner);
  }

  #[test]
  fn payload_root_keeps_a_flat_archive_as_is() {
    let dir = TempDir::new().expect("tempdir");
    let staging = dir.path().join("staging");
    fs::create_dir_all(&staging).expect("mkdir");
    fs::write(staging.join("system.img"), b"x").expect("write");
    assert_eq!(payload_root(&staging).expect("root"), staging);
  }

  #[test]
  fn payload_root_rejects_an_empty_extraction() {
    let dir = TempDir::new().expect("tempdir");
    let staging = dir.path().join("staging");
    fs::create_dir_all(&staging).expect("mkdir");
    assert!(payload_root(&staging).is_err());
  }

  #[test]
  fn extract_and_swap_installs_into_a_clean_target() {
    let dir = TempDir::new().expect("tempdir");
    let zip = make_fake_zip(dir.path(), "arm64-v8a", &[("system.img", b"new-image")]);
    let target = dir
      .path()
      .join("sdk/system-images/android-34/default/arm64-v8a");
    install(&zip, &target).expect("install");
    assert_eq!(
      fs::read(target.join("system.img")).expect("read"),
      b"new-image"
    );
  }

  #[test]
  fn extract_and_swap_replaces_an_existing_install() {
    let dir = TempDir::new().expect("tempdir");
    let target = dir.path().join("sdk/emulator");
    fs::create_dir_all(&target).expect("mkdir");
    fs::write(target.join("system.img"), b"old-image").expect("write");
    fs::write(target.join("stale-file"), b"gone").expect("write");

    let zip = make_fake_zip(dir.path(), "emulator", &[("system.img", b"new-image")]);
    install(&zip, &target).expect("install");

    assert_eq!(
      fs::read(target.join("system.img")).expect("read"),
      b"new-image"
    );
    assert!(!target.join("stale-file").exists());
  }

  #[test]
  fn a_failed_extraction_leaves_the_previous_install_untouched() {
    let dir = TempDir::new().expect("tempdir");
    let target = dir
      .path()
      .join("sdk/system-images/android-34/default/arm64-v8a");
    fs::create_dir_all(&target).expect("mkdir");
    fs::write(target.join("system.img"), b"working-image").expect("write");

    let not_a_zip = dir.path().join("corrupt.zip");
    fs::write(&not_a_zip, b"this is not a zip archive at all").expect("write");

    let error = install(&not_a_zip, &target).expect_err("must fail");
    assert!(!error.is_empty());
    assert_eq!(
      fs::read(target.join("system.img")).expect("read"),
      b"working-image",
      "the working install must survive a failed reinstall"
    );
  }

  #[test]
  fn extract_and_swap_removes_its_staging_directory() {
    let dir = TempDir::new().expect("tempdir");
    let target = dir.path().join("sdk/emulator");
    let zip = make_fake_zip(dir.path(), "emulator", &[("emulator", b"bin")]);
    install(&zip, &target).expect("install");

    let parent = target.parent().expect("parent");
    let leftovers: Vec<_> = fs::read_dir(parent)
      .expect("read")
      .filter_map(Result::ok)
      .filter(|e| e.file_name().to_string_lossy().starts_with('.'))
      .collect();
    assert!(
      leftovers.is_empty(),
      "staging/backup dirs must be cleaned up"
    );
  }

  #[test]
  fn extract_and_swap_handles_a_flat_archive() {
    let dir = TempDir::new().expect("tempdir");
    let zip = make_flat_zip(dir.path(), &[("adb", b"bin"), ("NOTICE", b"text")]);
    let target = dir.path().join("sdk/platform-tools");
    install(&zip, &target).expect("install");
    assert!(target.join("adb").exists());
    assert!(target.join("NOTICE").exists());
  }

  #[test]
  fn swap_into_place_restores_the_backup_when_the_move_fails() {
    let dir = TempDir::new().expect("tempdir");
    let target = dir.path().join("sdk/emulator");
    fs::create_dir_all(&target).expect("mkdir");
    fs::write(target.join("keep.txt"), b"original").expect("write");

    let missing = dir.path().join("nonexistent-payload");
    let error = swap_into_place(&missing, &target).expect_err("must fail");
    assert!(error.contains("install"), "{error}");
    assert_eq!(
      fs::read(target.join("keep.txt")).expect("read"),
      b"original",
      "the previous install must be restored"
    );
  }

  #[test]
  fn a_sweep_removes_a_dead_staging_and_restores_a_lost_install() {
    let dir = TempDir::new().expect("tempdir");
    let tag = dir.path().join("system-images/android-36/google_apis");
    // A killed process renamed the install to a backup and died before the
    // new one landed; its staging holds 4 GB of half-written image.
    let backup = tag.join(".arm64-v8a.previous-1-100");
    let staging = tag.join(".arm64-v8a.staging-1-101");
    fs::create_dir_all(&backup).expect("mkdir");
    fs::write(backup.join("system.img"), b"working").expect("write");
    fs::create_dir_all(&staging).expect("mkdir");
    fs::write(staging.join("system.img"), b"half").expect("write");

    sweep(dir.path());

    assert_eq!(
      fs::read(tag.join("arm64-v8a/system.img")).expect("restored"),
      b"working"
    );
    assert!(!backup.exists());
    assert!(!staging.exists());
  }

  #[test]
  fn a_sweep_drops_a_backup_when_the_install_is_there() {
    let dir = TempDir::new().expect("tempdir");
    fs::create_dir_all(dir.path().join("emulator")).expect("mkdir");
    let backup = dir.path().join(".emulator.previous-1-100");
    fs::create_dir_all(&backup).expect("mkdir");
    sweep(dir.path());
    assert!(!backup.exists());
    assert!(dir.path().join("emulator").exists());
  }

  #[test]
  fn a_sweep_leaves_this_process_alone() {
    let dir = TempDir::new().expect("tempdir");
    let own = unique_sibling(&dir.path().join("emulator"), STAGING);
    fs::create_dir_all(&own).expect("mkdir");
    sweep(dir.path());
    assert!(own.exists(), "an install of this process may be using it");
  }
}
