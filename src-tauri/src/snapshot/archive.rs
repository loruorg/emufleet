//! Writing and reading snapshot archives, with progress and cancel.
//!
//! The format is in [`super::portable`]. This module does the IO: it measures
//! what an export will hold, writes it beside the destination and moves it into
//! place only when it is complete, and unpacks an import with each file capped
//! at the size its manifest declares.

use super::portable::{
  self, AVD_PREFIX, ArchiveFile, ArchiveManifest, EntryTarget, MANIFEST_ENTRY, MAX_MANIFEST_BYTES,
  SNAPSHOT_PREFIX,
};
use super::{SnapshotError, SnapshotErrorKind, store};
use crate::sdk::installer::CancellationToken;
use std::collections::HashMap;
use std::fs;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

/// One read or write step. A cancel lands within one step.
const CHUNK: usize = 4 * 1024 * 1024;
/// A run of zeros this long becomes a hole in an unpacked file, so a sparse
/// disk image stays sparse.
const SPARSE_BLOCK: usize = 64 * 1024;
/// Deflate level. The disk images are large, so speed matters more than the
/// last few percent of size.
const DEFLATE_LEVEL: i64 = 1;
/// Free space kept on the volume beyond the archive's own size.
pub const SPACE_MARGIN_BYTES: u64 = 512 * 1024 * 1024;

/// What a long archive step reports and obeys.
pub struct Progress<'a> {
  /// Called with the payload bytes done so far.
  pub on_bytes: &'a mut dyn FnMut(u64),
  /// Polled between chunks. `true` stops the step.
  pub is_cancelled: &'a dyn Fn() -> bool,
}

fn cancelled() -> SnapshotError {
  SnapshotError::new(SnapshotErrorKind::Refused, "The transfer was cancelled.")
}

fn zip_error(action: &str, error: &zip::result::ZipError) -> SnapshotError {
  SnapshotError::new(
    SnapshotErrorKind::Io,
    format!("Could not {action} the snapshot archive: {error}"),
  )
}

// ---------------------------------------------------------------------------
// Export
// ---------------------------------------------------------------------------

/// The files of a flat directory, sorted, with their sizes.
fn flat_files(dir: &Path) -> Result<Vec<ArchiveFile>, SnapshotError> {
  let entries = fs::read_dir(dir).map_err(|e| SnapshotError::io("read", dir, &e))?;
  let mut files = Vec::new();
  for entry in entries.flatten() {
    let Ok(meta) = entry.path().symlink_metadata() else {
      continue;
    };
    if !meta.is_file() {
      continue;
    }
    if let Some(name) = entry.file_name().to_str() {
      files.push(ArchiveFile {
        name: name.to_string(),
        size_bytes: meta.len(),
      });
    }
  }
  files.sort_by(|a, b| a.name.cmp(&b.name));
  Ok(files)
}

/// The files of an AVD directory, without `snapshots/`, locks and scratch.
fn avd_files(avd_dir: &Path) -> Result<Vec<ArchiveFile>, SnapshotError> {
  let mut files = Vec::new();
  let mut stack = vec![(avd_dir.to_path_buf(), String::new())];
  while let Some((dir, prefix)) = stack.pop() {
    let entries = fs::read_dir(&dir).map_err(|e| SnapshotError::io("read", &dir, &e))?;
    for entry in entries.flatten() {
      let Some(name) = entry.file_name().to_str().map(str::to_string) else {
        continue;
      };
      if crate::fleet::clone::is_excluded(&name)
        || (prefix.is_empty() && name.eq_ignore_ascii_case(store::SNAPSHOTS_DIR))
      {
        continue;
      }
      let Ok(meta) = entry.path().symlink_metadata() else {
        continue;
      };
      let relative = format!("{prefix}{name}");
      if meta.is_dir() {
        stack.push((entry.path(), format!("{relative}/")));
      } else if meta.is_file() {
        files.push(ArchiveFile {
          name: relative,
          size_bytes: meta.len(),
        });
      }
    }
  }
  files.sort_by(|a, b| a.name.cmp(&b.name));
  Ok(files)
}

/// Everything about the source except the file lists.
#[derive(Debug, Clone)]
pub struct ExportContext {
  pub snapshot_name: String,
  pub source_device: String,
  pub source_avd: String,
  pub source_avd_dir: String,
  pub source_sdk_root: String,
  pub preset_id: String,
  pub api_level: u16,
  pub abi: String,
  pub tag: String,
  pub system_image: String,
  pub hardware: std::collections::BTreeMap<String, String>,
  pub emulator_version: Option<String>,
}

/// The manifest an export of this AVD will write.
pub fn plan_export(
  avd_dir: &Path,
  context: &ExportContext,
) -> Result<ArchiveManifest, SnapshotError> {
  super::policy::validate_snapshot_name(&context.snapshot_name).map_err(SnapshotError::invalid)?;
  let snapshot_dir = store::snapshots_dir(avd_dir).join(&context.snapshot_name);
  if !snapshot_dir.is_dir() {
    return Err(SnapshotError::new(
      SnapshotErrorKind::NotFound,
      format!(
        "There is no snapshot directory at {}.",
        snapshot_dir.display()
      ),
    ));
  }
  let files = flat_files(&snapshot_dir)?;
  if files.is_empty() {
    return Err(SnapshotError::new(
      SnapshotErrorKind::NotFound,
      format!(
        "The snapshot directory {} is empty, so there is nothing to export.",
        snapshot_dir.display()
      ),
    ));
  }
  let avd_files = avd_files(avd_dir)?;
  let total_bytes = files
    .iter()
    .chain(&avd_files)
    .map(|file| file.size_bytes)
    .fold(0u64, u64::saturating_add);
  let manifest = ArchiveManifest {
    format: portable::ARCHIVE_FORMAT,
    exported_at: chrono::Utc::now().to_rfc3339(),
    snapshot_name: context.snapshot_name.clone(),
    source_device: context.source_device.clone(),
    source_avd: context.source_avd.clone(),
    source_avd_dir: context.source_avd_dir.clone(),
    source_sdk_root: context.source_sdk_root.clone(),
    preset_id: context.preset_id.clone(),
    api_level: context.api_level,
    abi: context.abi.clone(),
    tag: context.tag.clone(),
    system_image: context.system_image.clone(),
    hardware: context.hardware.clone(),
    emulator_version: context.emulator_version.clone(),
    files,
    avd_files,
    total_bytes,
  };
  portable::validate_manifest(&manifest)?;
  Ok(manifest)
}

/// The temp file an export writes before it is complete.
pub fn part_path(destination: &Path) -> PathBuf {
  let mut name = destination
    .file_name()
    .map(|name| name.to_os_string())
    .unwrap_or_default();
  name.push(".part");
  destination.with_file_name(name)
}

/// Write an archive of `manifest` to `destination`.
///
/// The bytes go to a `.part` file beside it, renamed only when complete. On
/// any failure or cancel the `.part` file is removed.
pub fn write_archive(
  avd_dir: &Path,
  manifest: &ArchiveManifest,
  destination: &Path,
  progress: &mut Progress<'_>,
) -> Result<(), SnapshotError> {
  let temp = part_path(destination);
  let written = write_part(avd_dir, manifest, &temp, progress).and_then(|()| {
    fs::rename(&temp, destination).map_err(|e| SnapshotError::io("save", destination, &e))
  });
  if written.is_err() {
    let _ = fs::remove_file(&temp);
  }
  written
}

fn write_part(
  avd_dir: &Path,
  manifest: &ArchiveManifest,
  temp: &Path,
  progress: &mut Progress<'_>,
) -> Result<(), SnapshotError> {
  let file = fs::File::create(temp).map_err(|e| SnapshotError::io("create", temp, &e))?;
  let mut writer = zip::ZipWriter::new(std::io::BufWriter::new(file));
  let options = zip::write::SimpleFileOptions::default()
    .compression_method(zip::CompressionMethod::Deflated)
    .compression_level(Some(DEFLATE_LEVEL))
    .large_file(true);

  // The manifest goes first, so it reads without walking the disk images.
  let body = serde_json::to_vec_pretty(manifest).map_err(|e| {
    SnapshotError::new(
      SnapshotErrorKind::Io,
      format!("Could not write the snapshot manifest: {e}"),
    )
  })?;
  writer
    .start_file(MANIFEST_ENTRY, options)
    .map_err(|e| zip_error("write", &e))?;
  writer
    .write_all(&body)
    .map_err(|e| SnapshotError::io("write", temp, &e))?;

  let snapshot_dir = store::snapshots_dir(avd_dir).join(&manifest.snapshot_name);
  let sources = manifest
    .files
    .iter()
    .map(|file| {
      (
        format!("{SNAPSHOT_PREFIX}{}", file.name),
        snapshot_dir.join(&file.name),
      )
    })
    .chain(manifest.avd_files.iter().map(|file| {
      (
        format!("{AVD_PREFIX}{}", file.name),
        avd_dir.join(&file.name),
      )
    }));

  let mut buffer = vec![0u8; CHUNK];
  let mut done = 0u64;
  for (entry, source) in sources {
    let mut input = fs::File::open(&source).map_err(|e| SnapshotError::io("read", &source, &e))?;
    writer
      .start_file(entry, options)
      .map_err(|e| zip_error("write", &e))?;
    loop {
      if (progress.is_cancelled)() {
        return Err(cancelled());
      }
      let read = input
        .read(&mut buffer)
        .map_err(|e| SnapshotError::io("read", &source, &e))?;
      if read == 0 {
        break;
      }
      writer
        .write_all(&buffer[..read])
        .map_err(|e| SnapshotError::io("write", temp, &e))?;
      done = done.saturating_add(read as u64);
      (progress.on_bytes)(done);
    }
  }
  let mut inner = writer.finish().map_err(|e| zip_error("finish", &e))?;
  inner
    .flush()
    .map_err(|e| SnapshotError::io("write", temp, &e))?;
  Ok(())
}

// ---------------------------------------------------------------------------
// Import
// ---------------------------------------------------------------------------

fn open(archive: &Path) -> Result<zip::ZipArchive<std::io::BufReader<fs::File>>, SnapshotError> {
  let file = fs::File::open(archive).map_err(|e| SnapshotError::io("open", archive, &e))?;
  zip::ZipArchive::new(std::io::BufReader::new(file)).map_err(|e| zip_error("open", &e))
}

/// Read the manifest out of an archive, and check that it describes a real
/// export.
pub fn read_manifest(archive: &Path) -> Result<ArchiveManifest, SnapshotError> {
  let mut zip = open(archive)?;
  let entry = zip.by_name(MANIFEST_ENTRY).map_err(|_| {
    SnapshotError::invalid(format!(
      "{} is not an EmuFleet snapshot archive: it has no {MANIFEST_ENTRY}.",
      archive.display()
    ))
  })?;
  let mut body = String::new();
  entry
    .take(MAX_MANIFEST_BYTES)
    .read_to_string(&mut body)
    .map_err(|e| SnapshotError::io("read", archive, &e))?;
  let manifest: ArchiveManifest = serde_json::from_str(&body).map_err(|e| {
    SnapshotError::invalid(format!(
      "The manifest in {} could not be read: {e}",
      archive.display()
    ))
  })?;
  portable::validate_manifest(&manifest)?;
  Ok(manifest)
}

/// Check that every file the manifest lists is in the archive at its size.
/// Catches a truncated download before anything is written.
pub fn verify_entries(archive: &Path, manifest: &ArchiveManifest) -> Result<(), SnapshotError> {
  let mut zip = open(archive)?;
  for (name, size) in manifest.entries() {
    let entry = zip.by_name(&name).map_err(|_| {
      SnapshotError::invalid(format!(
        "The archive is incomplete: {name} is missing. Copy the file again."
      ))
    })?;
    if entry.size() != size {
      return Err(SnapshotError::invalid(format!(
        "The archive is damaged: {name} is {} bytes, and the manifest says {size}.",
        entry.size()
      )));
    }
  }
  Ok(())
}

/// Unpack every file the manifest lists into a new AVD directory.
///
/// The snapshot files go to `snapshots/<name>/`. Each file is cut off at the
/// size the manifest declares, and runs of zeros become holes.
pub fn extract(
  archive: &Path,
  manifest: &ArchiveManifest,
  avd_dir: &Path,
  progress: &mut Progress<'_>,
) -> Result<u64, SnapshotError> {
  let mut zip = open(archive)?;
  let snapshot_dir = store::snapshots_dir(avd_dir).join(&manifest.snapshot_name);
  let mut buffer = vec![0u8; CHUNK];
  let mut done = 0u64;
  for (name, size) in manifest.entries() {
    let out = match portable::archive_entry_target(&name) {
      Some(EntryTarget::Snapshot(file)) => snapshot_dir.join(file),
      Some(EntryTarget::Avd(relative)) => avd_dir.join(relative),
      None => {
        return Err(SnapshotError::invalid(format!(
          "Refusing to unpack {name}."
        )));
      }
    };
    if let Some(parent) = out.parent() {
      fs::create_dir_all(parent).map_err(|e| SnapshotError::io("create", parent, &e))?;
    }
    let entry = zip.by_name(&name).map_err(|e| zip_error("read", &e))?;
    let mut limited = entry.take(size.saturating_add(1));
    let mut sink = fs::File::create(&out).map_err(|e| SnapshotError::io("create", &out, &e))?;
    let mut length = 0u64;
    loop {
      if (progress.is_cancelled)() {
        return Err(cancelled());
      }
      let read = limited
        .read(&mut buffer)
        .map_err(|e| SnapshotError::io("read", archive, &e))?;
      if read == 0 {
        break;
      }
      length = length.saturating_add(read as u64);
      if length > size {
        return Err(SnapshotError::invalid(format!(
          "The archive is damaged: {name} is larger than its manifest says."
        )));
      }
      write_sparse(&mut sink, &buffer[..read]).map_err(|e| SnapshotError::io("write", &out, &e))?;
      done = done.saturating_add(read as u64);
      (progress.on_bytes)(done);
    }
    sink
      .set_len(length)
      .and_then(|()| sink.flush())
      .map_err(|e| SnapshotError::io("write", &out, &e))?;
  }
  Ok(done)
}

fn write_sparse(sink: &mut fs::File, bytes: &[u8]) -> std::io::Result<()> {
  for block in bytes.chunks(SPARSE_BLOCK) {
    if block.iter().all(|byte| *byte == 0) {
      sink.seek(SeekFrom::Current(block.len() as i64))?;
    } else {
      sink.write_all(block)?;
    }
  }
  Ok(())
}

/// Refuse when the volume that holds `path` has too little room.
pub fn require_space(path: &Path, bytes: u64, action: &str) -> Result<(), SnapshotError> {
  let Some(free) = crate::sdk::installer::free_space_bytes(path) else {
    return Ok(());
  };
  let needed = bytes.saturating_add(SPACE_MARGIN_BYTES);
  if free < needed {
    return Err(SnapshotError::new(
      SnapshotErrorKind::Io,
      format!(
        "There is not enough free space to {action}. It needs {} MB and the disk has {} MB free.",
        needed / (1024 * 1024),
        free / (1024 * 1024)
      ),
    ));
  }
  Ok(())
}

// ---------------------------------------------------------------------------
// Jobs
// ---------------------------------------------------------------------------

fn jobs() -> &'static Mutex<HashMap<String, CancellationToken>> {
  static JOBS: OnceLock<Mutex<HashMap<String, CancellationToken>>> = OnceLock::new();
  JOBS.get_or_init(Mutex::default)
}

fn with_jobs<T>(action: impl FnOnce(&mut HashMap<String, CancellationToken>) -> T) -> T {
  let mut guard = match jobs().lock() {
    Ok(guard) => guard,
    Err(poisoned) => poisoned.into_inner(),
  };
  action(&mut guard)
}

/// Register a transfer. `Err` when one with this key already runs.
pub fn begin(job: &str) -> Result<CancellationToken, SnapshotError> {
  with_jobs(|jobs| {
    if jobs.contains_key(job) {
      return Err(SnapshotError::new(
        SnapshotErrorKind::Refused,
        "A snapshot transfer for this device is already running.",
      ));
    }
    let token = CancellationToken::new();
    jobs.insert(job.to_string(), token.clone());
    Ok(token)
  })
}

/// Forget a transfer, however it ended.
pub fn end(job: &str) {
  with_jobs(|jobs| jobs.remove(job));
}

/// Cancel a running transfer. `false` when nothing runs under that key.
pub fn cancel(job: &str) -> bool {
  with_jobs(|jobs| match jobs.get(job) {
    Some(token) => {
      token.cancel();
      true
    }
    None => false,
  })
}

/// True while a transfer runs under this key.
pub fn running(job: &str) -> bool {
  with_jobs(|jobs| jobs.contains_key(job))
}

#[cfg(test)]
mod tests {
  use super::*;
  use std::collections::BTreeMap;

  fn context() -> ExportContext {
    ExportContext {
      snapshot_name: "signed-in".to_string(),
      source_device: "Pixel 9a".to_string(),
      source_avd: "emufleet_a".to_string(),
      source_avd_dir: "/old/emufleet_a.avd".to_string(),
      source_sdk_root: "/old/sdk".to_string(),
      preset_id: "pixel-9a".to_string(),
      api_level: 36,
      abi: "arm64-v8a".to_string(),
      tag: "google_apis".to_string(),
      system_image: "system-images/android-36/google_apis/arm64-v8a/".to_string(),
      hardware: BTreeMap::new(),
      emulator_version: None,
    }
  }

  fn make_avd(dir: &Path) {
    let snapshot = dir.join("snapshots").join("signed-in");
    fs::create_dir_all(&snapshot).expect("mkdir");
    fs::write(snapshot.join("ram.bin"), vec![9u8; 8192]).expect("ram");
    fs::write(snapshot.join("hardware.ini"), "hw.ramSize = 4096\n").expect("hw");
    let other = dir.join("snapshots").join("other");
    fs::create_dir_all(&other).expect("mkdir");
    fs::write(other.join("ram.bin"), b"other").expect("other");
    fs::write(dir.join("config.ini"), "AvdId=emufleet_a\n").expect("config");
    let mut disk = vec![0u8; 3 * SPARSE_BLOCK];
    disk[SPARSE_BLOCK] = 7;
    fs::write(dir.join("userdata-qemu.img.qcow2"), &disk).expect("disk");
    fs::write(dir.join("multiinstance.lock"), b"").expect("lock");
    fs::create_dir_all(dir.join("modem_simulator")).expect("mkdir");
    fs::write(dir.join("modem_simulator").join("sim.xml"), b"<sim/>").expect("sim");
  }

  fn quiet() -> (impl FnMut(u64), impl Fn() -> bool) {
    (|_| {}, || false)
  }

  #[test]
  fn an_export_carries_the_disks_and_only_its_own_snapshot() {
    let temp = tempfile::tempdir().expect("tempdir");
    let avd = temp.path().join("emufleet_a.avd");
    make_avd(&avd);
    let manifest = plan_export(&avd, &context()).expect("plan");
    let names: Vec<String> = manifest.entries().map(|(name, _)| name).collect();
    assert!(names.contains(&"snapshot/ram.bin".to_string()), "{names:?}");
    assert!(names.contains(&"avd/config.ini".to_string()), "{names:?}");
    assert!(
      names.contains(&"avd/userdata-qemu.img.qcow2".to_string()),
      "{names:?}"
    );
    assert!(
      names.contains(&"avd/modem_simulator/sim.xml".to_string()),
      "{names:?}"
    );
    assert!(
      !names.iter().any(|name| name.contains("other")),
      "{names:?}"
    );
    assert!(!names.iter().any(|name| name.contains("lock")), "{names:?}");
  }

  #[test]
  fn an_archive_round_trips_into_a_new_avd_byte_for_byte() {
    let temp = tempfile::tempdir().expect("tempdir");
    let avd = temp.path().join("emufleet_a.avd");
    make_avd(&avd);
    let manifest = plan_export(&avd, &context()).expect("plan");
    let archive = temp.path().join("out.emufleetsnap");
    let (mut on_bytes, is_cancelled) = quiet();
    write_archive(
      &avd,
      &manifest,
      &archive,
      &mut Progress {
        on_bytes: &mut on_bytes,
        is_cancelled: &is_cancelled,
      },
    )
    .expect("export");
    assert!(!part_path(&archive).exists());

    let read = read_manifest(&archive).expect("manifest");
    assert_eq!(read, manifest);
    verify_entries(&archive, &read).expect("entries");

    let target = temp.path().join("emufleet_b.avd");
    let (mut on_bytes, is_cancelled) = quiet();
    let written = extract(
      &archive,
      &read,
      &target,
      &mut Progress {
        on_bytes: &mut on_bytes,
        is_cancelled: &is_cancelled,
      },
    )
    .expect("extract");
    assert_eq!(written, manifest.total_bytes);
    for relative in [
      "config.ini",
      "userdata-qemu.img.qcow2",
      "modem_simulator/sim.xml",
      "snapshots/signed-in/ram.bin",
    ] {
      assert_eq!(
        fs::read(avd.join(relative)).expect("source"),
        fs::read(target.join(relative)).expect("copy"),
        "{relative}"
      );
    }
    assert!(!target.join("snapshots/other").exists());
  }

  #[test]
  fn a_cancelled_export_leaves_no_file_behind() {
    let temp = tempfile::tempdir().expect("tempdir");
    let avd = temp.path().join("emufleet_a.avd");
    make_avd(&avd);
    let manifest = plan_export(&avd, &context()).expect("plan");
    let archive = temp.path().join("out.emufleetsnap");
    let mut on_bytes = |_| {};
    let is_cancelled = || true;
    let error = write_archive(
      &avd,
      &manifest,
      &archive,
      &mut Progress {
        on_bytes: &mut on_bytes,
        is_cancelled: &is_cancelled,
      },
    )
    .expect_err("cancelled");
    assert!(error.message.contains("cancelled"), "{}", error.message);
    assert!(!archive.exists());
    assert!(!part_path(&archive).exists());
  }

  #[test]
  fn a_file_that_is_not_an_archive_is_refused_by_name() {
    let temp = tempfile::tempdir().expect("tempdir");
    let bogus = temp.path().join("holiday.zip");
    {
      let file = fs::File::create(&bogus).expect("create");
      let mut writer = zip::ZipWriter::new(file);
      writer
        .start_file("photo.jpg", zip::write::SimpleFileOptions::default())
        .expect("start");
      writer.write_all(b"not a snapshot").expect("write");
      writer.finish().expect("finish");
    }
    let error = read_manifest(&bogus).expect_err("must refuse");
    assert!(error.message.contains(MANIFEST_ENTRY), "{}", error.message);
    let junk = temp.path().join("junk.emufleetsnap");
    fs::write(&junk, b"this is not a zip file at all").expect("write");
    assert!(read_manifest(&junk).is_err());
  }

  #[test]
  fn a_file_larger_than_its_manifest_entry_is_refused() {
    let temp = tempfile::tempdir().expect("tempdir");
    let avd = temp.path().join("emufleet_a.avd");
    make_avd(&avd);
    let mut manifest = plan_export(&avd, &context()).expect("plan");
    let archive = temp.path().join("out.emufleetsnap");
    let (mut on_bytes, is_cancelled) = quiet();
    write_archive(
      &avd,
      &manifest,
      &archive,
      &mut Progress {
        on_bytes: &mut on_bytes,
        is_cancelled: &is_cancelled,
      },
    )
    .expect("export");
    // A manifest that understates a file, as a hostile one would.
    let ram = manifest
      .files
      .iter_mut()
      .find(|file| file.name == "ram.bin")
      .expect("ram");
    ram.size_bytes = 10;
    assert!(verify_entries(&archive, &manifest).is_err());
    let (mut on_bytes, is_cancelled) = quiet();
    let error = extract(
      &archive,
      &manifest,
      &temp.path().join("b.avd"),
      &mut Progress {
        on_bytes: &mut on_bytes,
        is_cancelled: &is_cancelled,
      },
    )
    .expect_err("refused");
    assert!(error.message.contains("larger"), "{}", error.message);
  }

  #[test]
  fn one_transfer_per_key_and_a_cancel_reaches_it() {
    let token = begin("job-test").expect("first");
    assert!(begin("job-test").is_err());
    assert!(running("job-test"));
    assert!(cancel("job-test"));
    assert!(token.is_cancelled());
    end("job-test");
    assert!(!cancel("job-test"));
  }
}
