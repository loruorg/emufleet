//! The steps of a round: what [`super::plan`] says is done here, on both
//! sides, and written into the record as soon as it is true.

use super::guest;
use super::host::{self, Part};
use super::manager;
use super::names;
use super::plan::{CERTAIN, Copy, Plan, Removal};
use super::record::{Common, Record, Stat};
use super::state::Status;
use super::tree::Entry;
use super::wire::{self, Fault, Files};
use super::worker::{Io, Worker, now, short_digest};
use std::collections::{BTreeMap, BTreeSet};
use std::fs::File;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// How often the record is written during a long copy.
const COMMIT: Duration = Duration::from_secs(10);
/// A file of Android that is older than this many seconds shows each change.
pub const SAME_SECOND: i64 = 1;
/// A shorter copy is not worth a message.
const SHOW: Duration = Duration::from_millis(700);
const BATCH_FILES: usize = 200;
const BATCH_BYTES: u64 = 32 * 1024 * 1024;

/// How far a round of copies is.
pub struct Progress {
  since: Instant,
  done: usize,
  total: usize,
  bytes: u64,
  total_bytes: u64,
  told: Option<Instant>,
}

impl Worker {
  pub fn carry_out(&mut self, root: &Path, plan: Plan, record: &mut Record) -> Io<()> {
    self.progress = Some(Progress {
      since: Instant::now(),
      done: 0,
      total: plan.to_android.len() + plan.to_computer.len(),
      bytes: 0,
      total_bytes: plan
        .to_android
        .iter()
        .chain(&plan.to_computer)
        .map(|copy| copy.from.size)
        .sum(),
      told: None,
    });
    let changes_android = !(plan.to_android.is_empty()
      && plan.move_android.is_empty()
      && plan.delete_android.is_empty());
    // Also what an app wrote there can still be lost with the emulator.
    self.unsettled = true;

    for key in &plan.forget {
      record.forget(key);
    }
    for (key, rel, common) in &plan.adopt {
      record.keep(key, *common);
      self.fresh.push((key.clone(), host::at(root, rel)));
    }

    let mut commands: Vec<String> = plan
      .aside_android
      .iter()
      .map(|(entry, to)| guest::rename(&entry.rel, to))
      .collect();
    let new_dirs = plan
      .folders_android
      .iter()
      .map(|(_, to)| parent(to))
      .filter(|dir| !dir.is_empty());
    commands.extend(guest::make_dirs(new_dirs));
    for (from, to) in &plan.folders_android {
      commands.push(guest::rename(from, to));
    }
    commands.extend(guest::make_dirs(
      plan.dirs_android.iter().map(String::as_str),
    ));
    commands.extend(moves_in_android(&plan));
    self.command(commands)?;
    for (entry, to) in &plan.aside_computer {
      let (from, to) = (host::at(root, &entry.rel), host::at(root, to));
      let same = matches!(host::look(&from), Ok(now) if now == Some((entry.size, entry.time)));
      // Without the new name, the copy that comes for the old one is refused.
      if same
        && matches!(host::look(&to), Ok(None))
        && let Err(e) = std::fs::rename(from, to)
      {
        log::info!("a file did not get another name on the computer: {e}");
      }
    }
    for (from, to) in &plan.folders_computer {
      let above = host::make_dirs(root, parent(to));
      let (from, to) = (host::at(root, from), host::at(root, to));
      // When it does not work, each file moves alone.
      if above.is_ok()
        && matches!(host::look(&to), Ok(None))
        && let Err(e) = std::fs::rename(&from, &to)
      {
        log::info!("a folder did not move on the computer: {e}");
      }
    }
    for rel in &plan.dirs_computer {
      if let Err(e) = host::make_dirs(root, rel) {
        log::info!("a folder could not be made on the computer: {e}");
      }
    }
    self.note_moves(root, &plan, record)?;

    self.copy_to_android(root, plan.to_android, record)?;
    self.copy_to_computer(root, plan.to_computer, record)?;

    self.delete_in_android(root, &plan.delete_android, &plan.rmdir_android, record)?;
    self.trash_on_computer(root, plan.trash_computer, &plan.rmdir_computer, record)?;
    if changes_android && let Some(session) = &self.session {
      guest::index(&self.serial, session.sdk, &|| self.link.go_on())?;
    }
    self.progress = None;
    Ok(())
  }

  /// Write down the renames that worked. The others are planned again.
  fn note_moves(&mut self, root: &Path, plan: &Plan, record: &mut Record) -> Io<()> {
    let targets: Vec<String> = plan
      .move_android
      .iter()
      .map(|step| step.to.clone())
      .collect();
    let found = self.stat(&targets)?;
    for (step, found) in plan.move_android.iter().zip(found) {
      match (found, step.other) {
        (Some(android), Some(computer)) if android == step.from.stat() => {
          record.forget(&step.was);
          record.keep(
            &step.key,
            Common {
              computer,
              android,
              again: false,
            },
          );
        }
        _ => {
          self.changed(&step.key);
          self.changed(&step.was);
        }
      }
    }
    for step in &plan.move_computer {
      let (from, to) = (host::at(root, &step.from.rel), host::at(root, &step.to));
      let dir = step.to.rsplit_once('/').map_or("", |(dir, _)| dir);
      let was = Some((step.from.size, step.from.time));
      let moved = host::make_dirs(root, dir).and_then(|()| {
        if host::look(&from)?.is_none() && host::look(&to)? == was {
          // It came with its folder.
          return Ok(true);
        }
        if host::look(&from)? != was || host::look(&to)?.is_some() {
          return Ok(false);
        }
        std::fs::rename(&from, &to).map(|()| true)
      });
      match (moved, step.other) {
        (Ok(true), Some(android)) => {
          record.forget(&step.was);
          record.keep(
            &step.key,
            Common {
              computer: step.from.stat(),
              android,
              again: false,
            },
          );
          self.fresh.push((step.key.clone(), to));
        }
        _ => {
          self.changed(&step.key);
          self.changed(&step.was);
        }
      }
    }
    Ok(())
  }

  fn copy_to_android(&mut self, root: &Path, copies: Vec<Copy>, record: &mut Record) -> Io<()> {
    let mut batch: Vec<Copy> = Vec::new();
    let mut bytes = 0;
    for copy in copies {
      if !batch.is_empty() && (batch.len() >= BATCH_FILES || bytes + copy.from.size > BATCH_BYTES) {
        self.send_batch(root, std::mem::take(&mut batch), record)?;
        bytes = 0;
      }
      bytes += copy.from.size;
      batch.push(copy);
    }
    if !batch.is_empty() {
      self.send_batch(root, batch, record)?;
    }
    Ok(())
  }

  /// Send some files, give them their names, and write down what arrived.
  fn send_batch(&mut self, root: &Path, batch: Vec<Copy>, record: &mut Record) -> Io<()> {
    let before = self.progress.as_ref().map(|p| (p.done, p.bytes));
    // One file that is refused is not sent twice.
    let sent = match self.send_files(root, &batch, batch.len() == 1)? {
      Some(sent) => sent,
      None => {
        // One of them was refused, and the answers do not say which one.
        if let (Some(progress), Some((done, bytes))) = (&mut self.progress, before) {
          progress.done = done;
          progress.bytes = bytes;
        }
        self.command([format!("rm -rf {0} && mkdir {0}", guest::part_dir())])?;
        self
          .send_files(root, &batch, true)?
          .unwrap_or_else(|| vec![false; batch.len()])
      }
    };

    let mut commands = Vec::new();
    let mut groups: BTreeSet<&str> = BTreeSet::new();
    for (n, copy) in batch.iter().enumerate() {
      let still = host::look(&host::at(root, &copy.from.rel)).ok().flatten()
        == Some((copy.from.size, copy.from.time));
      let waiting = waiting(n, copy);
      if !sent[n] || !still {
        commands.push(format!("rm -f {}", crate::adb::shell::quote_arg(&waiting)));
      } else if copy.keep_old {
        commands.extend(guest::place_empty(&waiting, &copy.to, self.android_now()));
      } else if let Some(expected) = copy.replaces {
        commands.push(guest::place_over(&waiting, &copy.to, expected));
      } else {
        groups.insert(parent(&copy.to));
      }
    }
    for dir in groups {
      commands.push(guest::place_new(&group_dir(dir), dir));
    }
    self.command(commands)?;

    let targets: Vec<String> = batch.iter().map(|copy| copy.to.clone()).collect();
    let found = self.stat(&targets)?;
    for ((copy, found), sent) in batch.iter().zip(found).zip(sent) {
      let wanted = copy.from.time.div_euclid(1_000_000_000);
      match found {
        Some(android)
          if sent && android.size == copy.from.size && (android.time - wanted).abs() <= 2 =>
        {
          record.keep(
            &copy.key,
            Common {
              computer: copy.from.stat(),
              android,
              again: false,
            },
          );
          self
            .fresh
            .push((copy.key.clone(), host::at(root, &copy.from.rel)));
          self.later.remove(&copy.key);
          self.unread.remove(&copy.key);
        }
        _ if self.unread.contains_key(&copy.key) => self.failed(&copy.key),
        _ => self.changed(&copy.key),
      }
    }
    self.commit_now_and_then(record)
  }

  /// Send files to the waiting folder. `None` when one was refused and
  /// `one_by_one` is off. A file that this computer cannot read is false.
  fn send_files(&mut self, root: &Path, batch: &[Copy], one_by_one: bool) -> Io<Option<Vec<bool>>> {
    let mut sent = vec![false; batch.len()];
    let mut open: Vec<usize> = Vec::new();
    for (n, copy) in batch.iter().enumerate() {
      let mut file = match File::open(host::at(root, &copy.from.rel)) {
        Ok(file) => file,
        Err(e) => {
          if e.kind() != io::ErrorKind::NotFound {
            self.unread.insert(copy.key.clone(), copy.from.rel.clone());
          }
          self.step(1);
          continue;
        }
      };
      let time = copy.from.time.div_euclid(1_000_000_000);
      let to = waiting(n, copy);
      let mut answer = self.with_files(|files, moved, go_on| {
        files.send(&to, time, &mut file, moved, go_on).map(|_| ())
      });
      if one_by_one && answer.is_ok() {
        answer = self.with_files(|files, _, go_on| files.sent(go_on));
      }
      match answer {
        Ok(()) if one_by_one => sent[n] = true,
        Ok(()) => open.push(n),
        Err(Fault::Lost(e)) => return Err(e),
        Err(Fault::Refused(why)) if one_by_one => {
          log::info!("Android refused a file: {why}");
          self.unread.insert(copy.key.clone(), copy.from.rel.clone());
          self.reopen()?;
        }
        Err(Fault::Computer(_)) if one_by_one => {
          self.unread.insert(copy.key.clone(), copy.from.rel.clone());
          self.reopen()?;
        }
        Err(_) => {
          self.reopen()?;
          return Ok(None);
        }
      }
      self.step(1);
    }
    for n in open {
      match self.with_files(|files, _, go_on| files.sent(go_on)) {
        Ok(()) => sent[n] = true,
        Err(Fault::Lost(e)) => return Err(e),
        Err(_) => {
          self.reopen()?;
          return Ok(None);
        }
      }
    }
    Ok(Some(sent))
  }

  /// Use the file service and show how far it is.
  fn with_files<T>(
    &mut self,
    work: impl FnOnce(&mut Files, &mut dyn FnMut(u64), wire::GoOn) -> Result<T, Fault>,
  ) -> Result<T, Fault> {
    let link = self.link.clone();
    let id = self.link.device_id().to_string();
    let Some(session) = &mut self.session else {
      return Err(Fault::Lost(io::Error::other("no connection")));
    };
    let progress = &mut self.progress;
    let mut moved = |bytes: u64| {
      if let Some(progress) = progress {
        progress.bytes += bytes;
        progress.tell(&id);
      }
    };
    work(&mut session.files, &mut moved, &|| link.go_on())
  }

  fn step(&mut self, files: usize) {
    if let Some(progress) = &mut self.progress {
      progress.done += files;
      progress.tell(self.link.device_id());
    }
  }

  fn copy_to_computer(&mut self, root: &Path, copies: Vec<Copy>, record: &mut Record) -> Io<()> {
    for copy in copies {
      let again = self.needs_another_look(&copy);
      match self.receive(root, &copy)? {
        Some(computer) => {
          record.keep(
            &copy.key,
            Common {
              computer,
              android: copy.from.stat(),
              again,
            },
          );
          self
            .fresh
            .push((copy.key.clone(), host::at(root, &copy.to)));
          self.later.remove(&copy.key);
          self.unread.remove(&copy.key);
        }
        None if self.unread.contains_key(&copy.key) => self.failed(&copy.key),
        None => self.changed(&copy.key),
      }
      self.step(1);
      self.commit_now_and_then(record)?;
    }
    Ok(())
  }

  /// Android tells times in seconds, so an app can write once more in the same
  /// second and nothing shows it. Such a small file is copied again.
  fn needs_another_look(&self, copy: &Copy) -> bool {
    let stat = copy.from.stat();
    copy.from.size <= CERTAIN && self.android_now() - stat.time <= SAME_SECOND
  }

  /// Bring one file to the computer. `None` when it did not work this time.
  fn receive(&mut self, root: &Path, copy: &Copy) -> Io<Option<Stat>> {
    let target = host::at(root, &copy.to);
    let part = host::make_dirs(root, parent(&copy.to)).and_then(|()| Part::beside(&target));
    let mut part = match part {
      Ok(part) => part,
      Err(e) => {
        log::info!("a file could not be made on the computer: {e}");
        self.unread.insert(copy.key.clone(), copy.to.clone());
        return Ok(None);
      }
    };
    let from = guest::at(&copy.from.rel);
    let came =
      self.with_files(|files, moved, go_on| files.receive(&from, &mut part.file, moved, go_on));
    match came {
      Ok(size) if size == copy.from.size => {}
      // It grew or shrank during the copy.
      Ok(_) => return Ok(None),
      Err(Fault::Lost(e)) => return Err(e),
      Err(Fault::Refused(_)) => {
        self.reopen()?;
        return Ok(None);
      }
      Err(Fault::Computer(e)) => {
        log::warn!("a file could not be written on the computer: {e}");
        self.unread.insert(copy.key.clone(), copy.to.clone());
        self.reopen()?;
        return Ok(None);
      }
    }
    if self.stat(std::slice::from_ref(&copy.from.rel))? != [Some(copy.from.stat())] {
      return Ok(None);
    }
    let mut expected = copy.replaces.map(|stat| (stat.size, stat.time));
    if copy.keep_old && host::look(&target).ok() == Some(expected) {
      if let Err(e) = host::to_trash(&target) {
        log::warn!("a file did not go to the trash, so an empty one does not replace it: {e}");
        self.unread.insert(copy.key.clone(), copy.to.clone());
        return Ok(None);
      }
      expected = None;
    }
    match part.finish(&target, copy.from.time, expected) {
      Ok(true) => Ok(
        host::look(&target)
          .ok()
          .flatten()
          .map(|(size, time)| Stat { size, time }),
      ),
      Ok(false) => Ok(None),
      Err(e) => {
        log::info!("a file did not get its name on the computer: {e}");
        self.unread.insert(copy.key.clone(), copy.to.clone());
        Ok(None)
      }
    }
  }

  fn android_now(&self) -> i64 {
    now() + self.session.as_ref().map_or(0, |session| session.ahead)
  }

  fn commit_now_and_then(&mut self, record: &mut Record) -> Io<()> {
    if self.committed.elapsed() < COMMIT {
      return Ok(());
    }
    let path = record.path.clone();
    self.commit(record, &path, self.trusted)
  }

  fn delete_in_android(
    &mut self,
    root: &Path,
    files: &[Removal],
    dirs: &[String],
    record: &mut Record,
  ) -> Io<()> {
    if files.is_empty() && dirs.is_empty() {
      return Ok(());
    }
    // Once more: really gone, and the folder still there.
    let gone: Vec<&Removal> = files
      .iter()
      .filter(|removal| matches!(host::look(&host::at(root, &removal.entry.rel)), Ok(None)))
      .collect();
    if host::identity(root).ok().as_deref() != Some(record.identity.as_str()) {
      return Ok(());
    }
    let rels: Vec<String> = gone
      .iter()
      .map(|removal| removal.entry.rel.clone())
      .collect();
    let there = self.stat(&rels)?;
    let going: Vec<&Removal> = gone
      .into_iter()
      .zip(there)
      .filter(|(removal, stat)| *stat == Some(removal.entry.stat()))
      .map(|(removal, _)| removal)
      .collect();
    // It can be the last copy, so it is put away and not deleted.
    let going_rels = going.iter().map(|removal| removal.entry.rel.as_str());
    self.command(
      guest::put_away(going_rels, self.android_now())
        .into_iter()
        .chain(dirs.iter().map(|rel| guest::remove_dir(rel))),
    )?;
    let rels: Vec<String> = going
      .iter()
      .map(|removal| removal.entry.rel.clone())
      .collect();
    let left = self.stat(&rels)?;
    for (removal, left) in going.into_iter().zip(left) {
      if left.is_none() {
        record.forget(&removal.key);
      } else {
        self.failed(&removal.key);
      }
    }
    Ok(())
  }

  fn trash_on_computer(
    &mut self,
    root: &Path,
    files: Vec<Removal>,
    dirs: &[String],
    record: &mut Record,
  ) -> Io<()> {
    if files.is_empty() && dirs.is_empty() {
      return Ok(());
    }
    // Once more: really gone in Android, and the same file here as before.
    let rels: Vec<String> = files
      .iter()
      .map(|removal| removal.entry.rel.clone())
      .collect();
    let there = self.stat(&rels)?;
    if self.mark()?.is_none_or(|(mark, _)| mark != record.mark) {
      return Err(io::Error::other("Android changed during the copy"));
    }
    let mut going: BTreeMap<String, Entry> = files
      .into_iter()
      .zip(there)
      .filter(|(removal, there)| {
        let entry = &removal.entry;
        there.is_none()
          && matches!(
            host::look(&host::at(root, &entry.rel)),
            Ok(Some(now)) if now == (entry.size, entry.time)
          )
      })
      .map(|(removal, _)| (removal.key, removal.entry))
      .collect();

    // A folder that goes with all it has is one piece in the trash. The
    // outer folders come first here.
    for dir in dirs.iter().rev() {
      let path = host::at(root, dir);
      let inside = format!("{}/", names::key(dir));
      if !going.keys().any(|key| key.starts_with(&inside))
        || !host::goes_whole(root, dir, &|rel| going.contains_key(&names::key(rel)))
      {
        continue;
      }
      self.link.go_on()?;
      if let Err(e) = host::to_trash(&path) {
        log::warn!("a folder did not go to the trash: {e}");
        continue;
      }
      going.retain(|key, _| {
        let went = key.starts_with(&inside);
        if went {
          record.forget(key);
        }
        !went
      });
    }
    for (key, entry) in going {
      self.link.go_on()?;
      match host::to_trash(&host::at(root, &entry.rel)) {
        Ok(()) => record.forget(&key),
        Err(e) => {
          // It is never deleted for good.
          log::warn!("a file did not go to the trash and stays: {e}");
          record.stay(&key, &entry.rel, entry.stat());
        }
      }
    }
    for dir in dirs {
      let path = host::at(root, dir);
      if path.is_dir() {
        host::remove_empty_dir(&path);
      }
    }
    Ok(())
  }

  /// Another folder comes. The copies of the old one go away in Android when
  /// their originals are still on the computer. All else moves to `Download`.
  pub fn clear_out(&mut self, old: &mut Record) -> Io<()> {
    // Before the first file goes: when the user takes the old folder back in
    // the middle of this, a file that is missing here was not deleted by them.
    old.distrust();
    old
      .save(&super::record::file_of(self.link.device_id()))
      .map_err(io::Error::other)?;

    let root = PathBuf::from(&old.path);
    let link = self.link.clone();
    let go_on = || link.go_on();
    let Some(session) = &mut self.session else {
      return Err(io::Error::other("no connection"));
    };
    session.watch = None;
    let tree = guest::walk(&mut session.files, &go_on)?;
    let same: Vec<(&Entry, &Common)> = tree
      .files
      .iter()
      .filter_map(|(key, entry)| Some((entry, old.files.get(key)?)))
      .filter(|(entry, common)| common.android == entry.stat())
      .collect();
    for some in same.chunks(BATCH_FILES) {
      // The look at the originals comes right before each deletion.
      let copies = some.iter().filter(|(entry, common)| {
        let original = host::look(&host::at(&root, &entry.rel)).ok().flatten();
        original == Some((common.computer.size, common.computer.time))
      });
      self.command(guest::remove(copies.map(|(entry, _)| entry.rel.as_str())))?;
    }
    self.command(tree.dirs.values().rev().map(|rel| guest::remove_dir(rel)))?;
    let name = root
      .file_name()
      .map(|name| name.to_string_lossy().into_owned())
      .filter(|name| names::android_stores(name))
      .unwrap_or_else(|| "Computer".to_string());
    self.command([guest::set_apart(&name)])
  }
}

impl Progress {
  fn tell(&mut self, device_id: &str) {
    let now = Instant::now();
    if now.duration_since(self.since) < SHOW
      || self
        .told
        .is_some_and(|told| now.duration_since(told) < Duration::from_millis(250))
    {
      return;
    }
    self.told = Some(now);
    manager::show(
      device_id,
      Status::Copying {
        done: self.done.min(self.total),
        total: self.total,
        bytes: self.bytes.min(self.total_bytes),
        total_bytes: self.total_bytes,
      },
    );
  }
}

/// The renames in Android. Files that keep their name go to their folder in
/// one call. What came with its folder is there already.
fn moves_in_android(plan: &Plan) -> Vec<String> {
  let came = |rel: &str| {
    plan.folders_android.iter().any(|(from, _)| {
      rel
        .strip_prefix(from.as_str())
        .is_some_and(|rest| rest.starts_with('/'))
    })
  };
  let mut commands = Vec::new();
  let mut into: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
  for step in &plan.move_android {
    let from = step.from.rel.as_str();
    if came(from) {
      continue;
    }
    let name = |rel: &str| rel.rsplit('/').next().unwrap_or(rel).to_string();
    if name(from) == name(&step.to) {
      into.entry(parent(&step.to)).or_default().push(from);
    } else {
      commands.push(guest::rename(from, &step.to));
    }
  }
  for (dir, files) in into {
    commands.extend(guest::move_into(files, dir));
  }
  commands
}

fn parent(rel: &str) -> &str {
  rel.rsplit_once('/').map_or("", |(dir, _)| dir)
}

/// The folder where the new files of one folder wait. A digest, because the
/// path itself can be too long for one name.
fn group_dir(dir: &str) -> String {
  format!("{}/{}", guest::part_dir(), short_digest(dir))
}

/// Where a file waits: under its own name when many go to their folder in one
/// step, else under its number.
fn waiting(n: usize, copy: &Copy) -> String {
  if copy.replaces.is_some() {
    format!("{}/{n}", guest::part_dir())
  } else {
    let name = copy.to.rsplit('/').next().unwrap_or(&copy.to);
    format!("{}/{name}", group_dir(parent(&copy.to)))
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  fn copy(rel: &str, size: u64) -> Copy {
    Copy {
      key: names::key(rel),
      from: Entry {
        rel: rel.to_string(),
        size,
        time: 0,
      },
      to: rel.to_string(),
      replaces: None,
      keep_old: false,
    }
  }

  #[test]
  fn files_of_one_folder_wait_together_and_replacements_alone() {
    let new = copy("My photos/ü 1.png", 1);
    let other = copy("My photos/2.png", 1);
    assert_eq!(parent(&waiting(0, &new)), parent(&waiting(7, &other)));
    assert!(waiting(0, &new).ends_with("/ü 1.png"));
    let mut over = copy("a", 1);
    over.replaces = Some(Stat { size: 1, time: 1 });
    assert_eq!(waiting(3, &over), format!("{}/3", guest::part_dir()));
  }
}
