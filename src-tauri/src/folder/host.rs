//! The computer's side: what is in the folder, writing a whole file at once,
//! and the system's trash.

use super::names;
use super::tree::{Entry, Tree};
use std::fs::{self, File, Metadata};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// The most files that a folder may have.
pub const MAX_FILES: usize = 50_000;
const MAX_DEPTH: usize = 64;
/// A part file of another run of EmuFleet that was not touched for this long
/// is left over from a run that was killed.
const PART_IS_OLD: Duration = Duration::from_secs(5);

/// Why the folder cannot be read at all.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Unreadable {
  /// It is not there: moved, deleted, or on a disk that is not connected.
  Gone,
  Denied(String),
  TooMany,
}

/// Nanoseconds since the epoch: a change within one second must be seen.
pub fn time_of(meta: &Metadata) -> i64 {
  let nanos = |span: Duration| i64::try_from(span.as_nanos()).unwrap_or(i64::MAX);
  match meta.modified() {
    Ok(at) => match at.duration_since(UNIX_EPOCH) {
      Ok(after) => nanos(after),
      Err(before) => -nanos(before.duration()),
    },
    Err(_) => 0,
  }
}

pub fn system_time(seconds: i64) -> SystemTime {
  let span = Duration::from_secs(seconds.unsigned_abs());
  if seconds < 0 {
    UNIX_EPOCH - span
  } else {
    UNIX_EPOCH + span
  }
}

/// Tells one folder from another that later has the same path, such as the
/// empty mount point of a disk that was taken out, or a folder from a backup.
///
/// The number and the time belong together, because each of them can come back:
/// a disk gives the number of a deleted folder to a new one, and Windows gives
/// a new folder the time of the one that had its name some seconds before.
pub fn identity(root: &Path) -> Result<String, Unreadable> {
  let meta = fs::metadata(root).map_err(|e| unreadable(&e))?;
  if !meta.is_dir() {
    return Err(Unreadable::Gone);
  }
  let number = number_on_disk(root, &meta).map_err(|e| unreadable(&e))?;
  // Some disks do not keep the time. The number has to do there.
  let made = meta
    .created()
    .ok()
    .and_then(|at| at.duration_since(UNIX_EPOCH).ok())
    .map_or(0, |span| span.as_nanos());
  Ok(format!("{number}-{made}"))
}

#[cfg(unix)]
fn number_on_disk(_: &Path, meta: &fs::Metadata) -> io::Result<String> {
  use std::os::unix::fs::MetadataExt;
  Ok(meta.ino().to_string())
}

/// With the serial number of the disk. NTFS counts in the number how often it
/// was given away.
#[cfg(windows)]
fn number_on_disk(root: &Path, _: &fs::Metadata) -> io::Result<String> {
  use std::os::windows::fs::OpenOptionsExt;
  /// `FILE_FLAG_BACKUP_SEMANTICS`, without which a folder cannot be opened.
  const FOLDER: u32 = 0x0200_0000;
  let folder = fs::OpenOptions::new()
    .access_mode(0)
    .custom_flags(FOLDER)
    .open(root)?;
  let found = winapi_util::file::information(&folder)?;
  Ok(format!(
    "{:x}-{:x}",
    found.volume_serial_number(),
    found.file_index()
  ))
}

fn unreadable(error: &io::Error) -> Unreadable {
  match error.kind() {
    io::ErrorKind::PermissionDenied => Unreadable::Denied(error.to_string()),
    _ => Unreadable::Gone,
  }
}

/// Read the whole folder. A part of it that cannot be read is in
/// [`Tree::closed`], so that nothing takes it for deleted.
pub fn walk(root: &Path) -> Result<Tree, Unreadable> {
  let mut tree = Tree::default();
  let mut queue = vec![(root.to_path_buf(), String::new(), 0usize)];
  while let Some((dir, rel, depth)) = queue.pop() {
    let mut entries = match fs::read_dir(&dir).and_then(Iterator::collect::<io::Result<Vec<_>>>) {
      Ok(entries) => entries,
      Err(e) if rel.is_empty() => return Err(unreadable(&e)),
      Err(e) if e.kind() == io::ErrorKind::NotFound => {
        // Deleted during the walk, or the disk went away: the root tells.
        identity(root)?;
        continue;
      }
      Err(_) => {
        tree.close(&rel);
        continue;
      }
    };
    // Of two names that differ only in case, each walk takes the same one.
    entries.sort_by_key(fs::DirEntry::file_name);
    let mut seen = 0usize;
    let mut own = 0usize;
    for entry in entries {
      let Some(name) = entry.file_name().to_str().map(str::to_string) else {
        tree
          .refused
          .push(join(&rel, &entry.file_name().to_string_lossy()));
        continue;
      };
      if !names::is_junk(&name) {
        own += 1;
      }
      if names::stays_out(&name) {
        if name.starts_with(names::PART_PREFIX) {
          own -= 1;
          remove_old_part(&entry.path());
        }
        continue;
      }
      let path = join(&rel, &name);
      let meta = match entry.metadata() {
        Ok(meta) => meta,
        Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
        Err(_) => {
          tree.close(&path);
          continue;
        }
      };
      // A link could lead out of the folder, and what it leads to inside of
      // the folder is there already.
      if meta.is_symlink() || !(meta.is_dir() || meta.is_file()) {
        own -= 1;
        continue;
      }
      seen += 1;
      if !names::android_stores(&name) {
        tree.refuse(path);
        continue;
      }
      if meta.is_dir() {
        if depth >= MAX_DEPTH {
          tree.refuse(path);
          continue;
        }
        queue.push((entry.path(), path, depth + 1));
      } else {
        tree.add_file(Entry {
          rel: path,
          size: meta.len(),
          time: time_of(&meta),
        });
        if tree.files.len() > MAX_FILES {
          return Err(Unreadable::TooMany);
        }
      }
    }
    // A folder with hidden files alone is no folder of the user's in Android.
    if !rel.is_empty() && (seen > 0 || own == 0) {
      tree.add_dir(rel);
    }
  }
  Ok(tree)
}

pub fn join(dir: &str, name: &str) -> String {
  if dir.is_empty() {
    name.to_string()
  } else {
    format!("{dir}/{name}")
  }
}

/// The path of a file in the folder. The parts are joined one by one, so that
/// a separator of the other system cannot come in through a name.
pub fn at(root: &Path, rel: &str) -> PathBuf {
  rel.split('/').fold(root.to_path_buf(), |mut path, part| {
    path.push(part);
    path
  })
}

/// The file as it is now, or `None` when it is not there.
pub fn look(path: &Path) -> io::Result<Option<(u64, i64)>> {
  match fs::symlink_metadata(path) {
    Ok(meta) => Ok(Some((meta.len(), time_of(&meta)))),
    Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
    Err(e) => Err(e),
  }
}

fn remove_old_part(path: &Path) {
  let own = format!("{}{}-", names::PART_PREFIX, std::process::id());
  let name = path.file_name().unwrap_or_default().to_string_lossy();
  let old = fs::metadata(path)
    .and_then(|meta| meta.modified())
    .is_ok_and(|at| at.elapsed().is_ok_and(|age| age > PART_IS_OLD));
  if !name.starts_with(&own) && old {
    // It stays for the next walk when it cannot be removed.
    let _ = fs::remove_file(path);
  }
}

/// Make the folders above a file. A link among them could lead out of the
/// folder, so it is refused.
pub fn make_dirs(root: &Path, rel_dir: &str) -> io::Result<()> {
  let mut path = root.to_path_buf();
  for part in rel_dir.split('/').filter(|part| !part.is_empty()) {
    path.push(part);
    match fs::symlink_metadata(&path) {
      Ok(meta) if meta.is_dir() => {}
      Ok(_) => {
        return Err(io::Error::other(format!("{part} is not a folder")));
      }
      Err(e) if e.kind() == io::ErrorKind::NotFound => match fs::create_dir(&path) {
        Err(e) if e.kind() != io::ErrorKind::AlreadyExists => return Err(e),
        _ => {}
      },
      Err(e) => return Err(e),
    }
  }
  Ok(())
}

/// A file on its way to the computer. It has a hidden name until it is whole,
/// and goes away when it is dropped before that.
pub struct Part {
  path: PathBuf,
  pub file: File,
}

impl Part {
  pub fn beside(target: &Path) -> io::Result<Self> {
    static COUNT: AtomicU64 = AtomicU64::new(0);
    let name = format!(
      "{}{}-{}.part",
      names::PART_PREFIX,
      std::process::id(),
      COUNT.fetch_add(1, Ordering::Relaxed)
    );
    let path = target.with_file_name(name);
    let file = File::create(&path)?;
    Ok(Self { path, file })
  }

  /// Give the file its time and its name. `expected` is the file that the
  /// name has now: another one there is newer than the plan, and stays.
  /// Returns false in that case.
  pub fn finish(self, target: &Path, time: i64, expected: Option<(u64, i64)>) -> io::Result<bool> {
    // Several emulators can have the same folder.
    static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());
    self.file.set_modified(system_time(time))?;
    let _turn = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    if look(target)? != expected {
      return Ok(false);
    }
    // A script that was changed in Android can still run here.
    #[cfg(unix)]
    if expected.is_some() {
      self
        .file
        .set_permissions(fs::metadata(target)?.permissions())?;
    }
    fs::rename(&self.path, target)?;
    Ok(true)
  }
}

impl Drop for Part {
  fn drop(&mut self) {
    // Gone already after a rename.
    let _ = fs::remove_file(&self.path);
  }
}

/// A file that nobody touched for this long is on the disk.
const ON_DISK: Duration = Duration::from_secs(600);

/// Written or made so lately that a power cut could still empty it.
fn is_new(meta: &Metadata) -> bool {
  let age =
    |at: io::Result<SystemTime>| at.map_or(Duration::ZERO, |at| at.elapsed().unwrap_or_default());
  #[cfg(unix)]
  let made = {
    use std::os::unix::fs::MetadataExt;
    // The time of the last change of any kind: a copy can bring an old time.
    age(Ok(system_time(meta.ctime())))
  };
  #[cfg(not(unix))]
  let made = age(meta.created());
  age(meta.modified()).min(made) < ON_DISK
}

/// Write new files among these to the disk. The record may only call a file
/// known when a power cut cannot empty it again. False for a file where that
/// failed.
pub fn make_durable(paths: &[PathBuf]) -> Vec<bool> {
  let done = paths
    .iter()
    .map(|path| {
      if fs::metadata(path).is_ok_and(|meta| !is_new(&meta)) {
        return true;
      }
      // Windows flushes only a file that is open for writing.
      File::options()
        .read(true)
        .write(cfg!(windows))
        .open(path)
        .and_then(|file| file.sync_all())
        .is_ok()
    })
    .collect();
  #[cfg(unix)]
  {
    let dirs: std::collections::BTreeSet<_> =
      paths.iter().filter_map(|path| path.parent()).collect();
    for dir in dirs {
      // Some file systems have no such call. The files themselves are safe.
      let _ = File::open(dir).and_then(|dir| dir.sync_all());
    }
  }
  done
}

/// Move a file or folder to the system's trash.
pub fn to_trash(path: &Path) -> Result<(), String> {
  #[cfg(target_os = "macos")]
  {
    use trash::macos::{DeleteMethod, TrashContextExtMacos};
    let mut context = trash::TrashContext::default();
    // The other way asks Finder by script, which needs a permission dialog.
    context.set_delete_method(DeleteMethod::NsFileManager);
    context.delete(path).map_err(|e| e.to_string())
  }
  #[cfg(not(target_os = "macos"))]
  {
    trash::delete(path).map_err(|e| e.to_string())
  }
}

/// Everything in a folder that is to go is in `going` or made by a file
/// manager, so the folder can go as one piece.
pub fn goes_whole(root: &Path, rel_dir: &str, going: &dyn Fn(&str) -> bool) -> bool {
  let Ok(entries) = fs::read_dir(at(root, rel_dir)) else {
    return false;
  };
  entries.into_iter().all(|entry| {
    let Ok(entry) = entry else {
      return false;
    };
    let Some(name) = entry.file_name().to_str().map(str::to_string) else {
      return false;
    };
    let rel = join(rel_dir, &name);
    match entry.file_type() {
      Ok(kind) if kind.is_dir() => goes_whole(root, &rel, going),
      Ok(_) => names::is_junk(&name) || going(&rel),
      Err(_) => false,
    }
  })
}

/// Remove an empty folder. What a file manager left in it goes too, nothing
/// else does. Returns whether the folder is gone.
pub fn remove_empty_dir(path: &Path) -> bool {
  if let Ok(entries) = fs::read_dir(path) {
    let entries: Vec<_> = entries.flatten().collect();
    if entries.iter().all(|entry| {
      entry.file_type().is_ok_and(|kind| kind.is_file())
        && names::is_junk(&entry.file_name().to_string_lossy())
    }) {
      for entry in entries {
        // Then the folder is not empty and stays.
        let _ = fs::remove_file(entry.path());
      }
    }
  }
  fs::remove_dir(path).is_ok()
}

#[cfg(test)]
mod tests {
  use super::*;

  fn write(root: &Path, rel: &str, text: &str) {
    let path = at(root, rel);
    fs::create_dir_all(path.parent().expect("parent")).expect("mkdir");
    fs::write(path, text).expect("write");
  }

  #[test]
  fn hidden_files_and_links_stay_out_of_the_tree() {
    let outside = tempfile::tempdir().expect("outside");
    write(outside.path(), "secret.txt", "s");
    let root = tempfile::tempdir().expect("root");
    write(root.path(), "a.txt", "a");
    write(root.path(), "Sub/b.txt", "b");
    write(root.path(), "Sub/.hidden", "h");
    write(root.path(), ".git/config", "c");
    write(root.path(), "only-hidden/.env", "e");
    write(root.path(), "junk/.DS_Store", "d");
    fs::create_dir(root.path().join("empty")).expect("mkdir");
    #[cfg(unix)]
    {
      std::os::unix::fs::symlink(outside.path(), root.path().join("out")).expect("link");
      std::os::unix::fs::symlink(
        outside.path().join("secret.txt"),
        root.path().join("out.txt"),
      )
      .expect("link");
    }
    let tree = walk(root.path()).expect("walk");
    let files: Vec<_> = tree.files.keys().cloned().collect();
    assert_eq!(files, ["a.txt", "sub/b.txt"]);
    let dirs: Vec<_> = tree.dirs.values().cloned().collect();
    assert_eq!(dirs, ["empty", "junk", "Sub"]);
  }

  #[test]
  fn a_folder_that_is_not_there_is_gone_and_not_empty() {
    let root = tempfile::tempdir().expect("root");
    let missing = root.path().join("unplugged");
    assert_eq!(walk(&missing).err(), Some(Unreadable::Gone));
    assert_eq!(identity(&missing).err(), Some(Unreadable::Gone));
  }

  #[cfg(unix)]
  #[test]
  fn a_part_that_cannot_be_read_is_closed_and_not_deleted() {
    use std::os::unix::fs::PermissionsExt;
    let root = tempfile::tempdir().expect("root");
    write(root.path(), "locked/a.txt", "a");
    let locked = root.path().join("locked");
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o000)).expect("chmod");
    let readable = fs::read_dir(&locked).is_ok();
    let tree = walk(root.path());
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o755)).expect("chmod");
    if !readable {
      assert!(tree.expect("walk").is_closed("locked/a.txt"));
    }
  }

  #[test]
  fn a_new_folder_at_the_same_path_is_another_folder() {
    let parent = tempfile::tempdir().expect("parent");
    let path = parent.path().join("disk");
    let moved = parent.path().join("moved");
    let make = || {
      // The clock of a disk has steps of some milliseconds.
      std::thread::sleep(Duration::from_millis(50));
      fs::create_dir(&path).expect("mkdir");
      identity(&path).expect("identity")
    };
    let first = make();
    assert_eq!(identity(&path), Ok(first.clone()), "it stays the same");
    write(&path, "a.txt", "a");
    assert_eq!(identity(&path), Ok(first.clone()), "also with a new file");

    fs::rename(&path, &moved).expect("move");
    let second = make();
    assert_ne!(second, first, "the old one was moved away");
    fs::remove_dir(&path).expect("remove");
    assert_ne!(make(), second, "the old one was deleted");
    assert_eq!(identity(&moved), Ok(first), "it moves with the folder");
  }

  #[test]
  fn a_part_never_replaces_a_file_that_changed_meanwhile() {
    let root = tempfile::tempdir().expect("root");
    write(root.path(), "a.txt", "old");
    let target = root.path().join("a.txt");
    let expected = look(&target).expect("look");
    let part = Part::beside(&target).expect("part");
    fs::write(&target, "changed by the user").expect("write");
    assert!(!part.finish(&target, 5, expected).expect("finish"));
    assert_eq!(
      fs::read_to_string(&target).expect("read"),
      "changed by the user"
    );
    assert_eq!(fs::read_dir(root.path()).expect("dir").count(), 1);
  }

  #[test]
  fn a_finished_part_has_the_time_and_leaves_nothing_behind() {
    use std::io::Write;
    let root = tempfile::tempdir().expect("root");
    let target = root.path().join("new.txt");
    let mut part = Part::beside(&target).expect("part");
    part.file.write_all(b"whole").expect("write");
    assert!(part.finish(&target, 1_700_000_000, None).expect("finish"));
    assert_eq!(
      look(&target).expect("look"),
      Some((5, 1_700_000_000_000_000_000))
    );
    assert_eq!(fs::read_dir(root.path()).expect("dir").count(), 1);
  }

  #[cfg(unix)]
  #[test]
  fn a_replaced_file_keeps_its_permissions() {
    use std::os::unix::fs::PermissionsExt;
    let root = tempfile::tempdir().expect("root");
    write(root.path(), "run.sh", "old");
    let target = root.path().join("run.sh");
    fs::set_permissions(&target, fs::Permissions::from_mode(0o750)).expect("chmod");
    let expected = look(&target).expect("look");
    let part = Part::beside(&target).expect("part");
    assert!(part.finish(&target, 5, expected).expect("finish"));
    let mode = fs::metadata(&target).expect("meta").permissions().mode();
    assert_eq!(mode & 0o777, 0o750);
  }

  #[test]
  fn a_file_that_is_not_there_cannot_be_made_durable() {
    let root = tempfile::tempdir().expect("root");
    write(root.path(), "a/b.txt", "b");
    let paths = [root.path().join("a/b.txt"), root.path().join("missing")];
    assert_eq!(make_durable(&paths), [true, false]);
  }

  #[test]
  fn a_dropped_part_is_gone() {
    let root = tempfile::tempdir().expect("root");
    drop(Part::beside(&root.path().join("x")).expect("part"));
    assert_eq!(fs::read_dir(root.path()).expect("dir").count(), 0);
  }

  #[test]
  fn a_folder_with_a_hidden_file_does_not_go_whole() {
    let root = tempfile::tempdir().expect("root");
    write(root.path(), "a/1.txt", "1");
    write(root.path(), "a/.DS_Store", "d");
    write(root.path(), "b/1.txt", "1");
    write(root.path(), "b/.env", "e");
    let going = |rel: &str| rel.ends_with("1.txt");
    assert!(goes_whole(root.path(), "a", &going));
    assert!(!goes_whole(root.path(), "b", &going));
    assert!(!remove_empty_dir(&root.path().join("b")));
    fs::remove_file(root.path().join("a/1.txt")).expect("rm");
    assert!(remove_empty_dir(&root.path().join("a")));
  }

  #[cfg(unix)]
  #[test]
  fn a_link_in_the_path_is_refused() {
    let outside = tempfile::tempdir().expect("outside");
    let root = tempfile::tempdir().expect("root");
    std::os::unix::fs::symlink(outside.path(), root.path().join("out")).expect("link");
    assert!(make_dirs(root.path(), "out/deep").is_err());
    make_dirs(root.path(), "real/deep").expect("real");
    assert!(root.path().join("real/deep").is_dir());
  }
}
