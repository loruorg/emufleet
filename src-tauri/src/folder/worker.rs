//! Keeps one emulator and its folder the same while the emulator runs: one
//! thread that sleeps until a side changes.

use super::guest::{self, RESERVE};
use super::host::{self, Unreadable};
use super::plan::{self, Copy, Plan, Trust, Verdicts};
use super::record::{self, Common, Record, Stat};
use super::state::Status;
use super::steps::Progress;
use super::tree::{Entry, Tree};
use super::watch::{self, Signal};
use super::wire::{self, Fault, Files};
use super::{Link, manager};
use crate::adb::serial::Serial;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fs::File;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// How long after a change the folder is read. A program writes a file in
/// several steps.
const DEBOUNCE: Duration = Duration::from_millis(300);
/// How long a new file must stay the same before it counts as whole.
const SETTLE: Duration = Duration::from_millis(500);
/// A file that was changed longer ago than this is whole.
const FRESH_SECS: i64 = 2;
/// How long a file must be missing before it counts as deleted. Many programs
/// save by deleting the file and writing it again.
const MISSING: Duration = Duration::from_millis(800);
/// How often a problem is looked at again, and how often the worker looks
/// whether the emulator still runs.
const LOOK: Duration = Duration::from_secs(2);
/// How often both sides are read although nobody said that they changed.
const SAFETY: Duration = Duration::from_secs(60);
/// The same, when a side has no way to say so.
const UNWATCHED: Duration = Duration::from_secs(10);
/// After this many watches that ended at once, there is no watch.
const MAX_STILLBORN: usize = 3;
const AGAIN: Duration = Duration::from_millis(700);
const LONGEST_AGAIN: Duration = Duration::from_secs(12);
const RETRY: Duration = Duration::from_secs(30);
const LONGEST_RETRY: Duration = Duration::from_secs(600);

/// The first copy asks when the folder is larger than this.
const LARGE: u64 = 5_000_000_000;
/// Below this the free space is not asked for.
const SMALL: u64 = 16 * 1024 * 1024;

pub type Io<T> = io::Result<T>;

/// The connections to one emulator.
pub struct Session {
  pub(super) files: Files,
  pub(super) sdk: u32,
  /// Seconds that Android's clock is ahead.
  ahead: i64,
  pub(super) watch: Option<watch::Android>,
}

/// Files seen in the last look, to know which ones are still being written.
#[derive(Default)]
struct Seen {
  at: Option<Instant>,
  computer: HashMap<String, Stat>,
  android: HashMap<String, Stat>,
}

pub struct Worker {
  pub(super) link: Link,
  pub(super) serial: Serial,
  signals: Receiver<Signal>,
  sender: Sender<Signal>,
  record_file: PathBuf,
  pub(super) session: Option<Session>,
  /// The watch on the computer, and the folder that it is for: another one
  /// at the same path needs a watch of its own.
  host_watch: Option<(String, notify::RecommendedWatcher)>,
  host_unwatched: bool,
  guest_unwatched: bool,
  /// Watches in Android that ended at once.
  stillborn: usize,
  seen: Seen,
  /// Files that are gone, since when.
  missing: HashMap<String, Instant>,
  /// Files that failed, and when they get their next try.
  pub(super) later: HashMap<String, (Instant, Duration)>,
  /// Files that could not be copied, by key.
  pub(super) unread: BTreeMap<String, String>,
  due: Instant,
  /// The user said yes to the present question.
  confirmed: bool,
  pub(super) progress: Option<Progress>,
  pub(super) committed: Instant,
  dirty: bool,
  /// The last trouble in the log, so that it is there once.
  trouble: String,
}

impl Worker {
  pub fn new(
    link: Link,
    serial: Serial,
    signals: Receiver<Signal>,
    sender: Sender<Signal>,
  ) -> Self {
    let record_file = record::file_of(link.device_id());
    Self {
      link,
      serial,
      signals,
      sender,
      record_file,
      session: None,
      host_watch: None,
      host_unwatched: false,
      guest_unwatched: false,
      stillborn: 0,
      seen: Seen::default(),
      missing: HashMap::new(),
      later: HashMap::new(),
      unread: BTreeMap::new(),
      due: Instant::now(),
      confirmed: false,
      progress: None,
      committed: Instant::now(),
      dirty: false,
      trouble: String::new(),
    }
  }

  /// Run until the emulator stops or has no folder.
  pub fn run(mut self) {
    let mut record = Record::load(&self.record_file);
    loop {
      while self.link.runs() {
        self.link.settle();
        let Some(path) = self.link.path() else {
          manager::detach(&self.record_file);
          break;
        };
        if self.link.rest.is_asked() {
          self.session = None;
          self.link.rest.answer();
          self.wait(Instant::now() + LOOK);
          self.due = Instant::now();
          continue;
        }
        if self.link.is_paused() {
          self.wait(Instant::now() + LOOK);
          continue;
        }
        if Instant::now() < self.due {
          self.wait(self.due);
          continue;
        }
        self.due = Instant::now() + SAFETY;
        if let Err(e) = self.round(&path, &mut record) {
          let trouble = e.to_string();
          // A stop, a pause and a change of the setting end a round, too.
          if self.link.go_on().is_ok() && trouble != self.trouble {
            log::info!("the folder of {} waits: {trouble}", self.link.device_id());
            self.trouble = trouble;
          }
          if self.progress.take().is_some() {
            self.show(Status::Idle);
          }
          self.session = None;
          self.due = Instant::now() + LOOK;
        }
      }
      self.session = None;
      if manager::leave(&self.link, &self.signals) {
        self.link.rest.answer();
        return;
      }
      record = Record::load(&self.record_file);
      self.due = Instant::now();
    }
  }

  /// Sleep until `until`, or until something happens.
  fn wait(&mut self, until: Instant) {
    let span = until.saturating_duration_since(Instant::now()).min(LOOK);
    match self.signals.recv_timeout(span) {
      Ok(signal) => self.hear(signal),
      Err(RecvTimeoutError::Timeout) => {}
      // The worker itself holds a sender, so this cannot happen.
      Err(RecvTimeoutError::Disconnected) => std::thread::sleep(span),
    }
  }

  fn hear(&mut self, signal: Signal) {
    let soon = Instant::now() + DEBOUNCE;
    match signal {
      Signal::Changed => self.due = self.due.min(soon),
      Signal::Ended(stillborn) => {
        // A lost connection ends it early, too. The next round shows that.
        if stillborn && !self.guest_unwatched && self.link.runs() {
          self.stillborn += 1;
          if self.stillborn >= MAX_STILLBORN {
            log::warn!(
              "Android of {} cannot say that a file changed, so it is read every {} s",
              self.link.device_id(),
              UNWATCHED.as_secs()
            );
            self.guest_unwatched = true;
          }
        }
        if let Some(session) = &mut self.session {
          session.watch = None;
        }
        self.due = self.due.min(soon);
      }
      Signal::Wake => self.due = Instant::now(),
      Signal::Confirm => {
        self.confirmed = true;
        self.later.clear();
        self.due = Instant::now();
      }
    }
  }

  fn look_again(&mut self, after: Duration) {
    self.due = self.due.min(Instant::now() + after);
  }

  fn show(&self, status: Status) {
    manager::show(self.link.device_id(), status);
  }

  /// Read both sides and make them the same.
  fn round(&mut self, path: &str, record: &mut Option<Record>) -> Io<()> {
    self.link.go_on()?;
    self.connect()?;
    let root = PathBuf::from(path);

    if record.as_ref().is_some_and(|record| record.path != path) {
      if let Some(old) = record.as_ref() {
        self.clear_out(old)?;
      }
      record::remove(&self.record_file);
      *record = None;
      self.seen = Seen::default();
      self.unread.clear();
      self.host_watch = None;
      self.session = None;
      self.connect()?;
    }

    let (identity, computer) = match host::identity(&root)
      .and_then(|identity| host::walk(&root).map(|tree| (identity, tree)))
    {
      Ok(found) => found,
      Err(why) => {
        self.host_watch = None;
        self.show(match why {
          Unreadable::Gone => Status::Gone,
          Unreadable::Denied(_) => Status::Denied,
          Unreadable::TooMany => Status::TooMany {
            limit: host::MAX_FILES,
          },
        });
        self.look_again(LOOK);
        return Ok(());
      }
    };
    self.watch_computer(&root, &identity);
    let confirmed = std::mem::take(&mut self.confirmed);

    let mark = self.mark()?;
    let record = match record {
      Some(record) => record,
      None => {
        if mark
          .as_ref()
          .is_some_and(|(_, owner)| *owner != owner_of(path))
        {
          // Files of another folder, from before a copy of the emulator.
          self.command([guest::set_apart("Computer")])?;
          self.session = None;
          self.connect()?;
        }
        record.insert(Record::new(path.to_string(), identity.clone()))
      }
    };

    let go_on = self.link.clone();
    let Some(session) = self.session.as_mut() else {
      return Err(io::Error::other("no connection"));
    };
    let mut android = guest::walk(&mut session.files, &|| go_on.go_on())?;
    let ahead = session.ahead;
    let mut computer = computer;
    let mut trust = Trust {
      computer: record.identity == identity,
      android: mark.is_some_and(|(mark, _)| mark == record.mark),
    };

    if plan::is_suddenly_empty(&computer, record) {
      if !confirmed {
        self.show(Status::Empty);
        return Ok(());
      }
      trust = Trust {
        computer: false,
        android: false,
      };
    }

    self.watch_android(&android)?;
    self.hold_back(&mut computer, &mut android, record, ahead);

    let windows = cfg!(windows);
    let mut plan = plan::plan(
      &computer,
      &android,
      record,
      trust,
      &Verdicts::default(),
      windows,
      ahead,
    );
    if !plan.compare.is_empty() {
      let verdicts = self.compare(&root, &computer, &android, &plan.compare)?;
      plan = plan::plan(
        &computer, &android, record, trust, &verdicts, windows, ahead,
      );
      // A file that could not be read is looked at in a later round.
      plan.compare.clear();
    }
    self.hold_deletions(&mut plan);

    let mut full = 0;
    let bytes = plan.bytes_to_android();
    if bytes > SMALL {
      let free = guest::free(&self.serial, &|| self.link.go_on())?;
      let room = free.saturating_sub(RESERVE);
      if !record.agreed && !confirmed && (bytes > LARGE || bytes > room) {
        self.show(Status::Large { bytes, free });
        return Ok(());
      }
      record.agreed |= confirmed;
      full = leave_out(&mut plan.to_android, room);
    }

    if confirmed {
      let known = match manager::status(self.link.device_id()) {
        Status::Names { .. } => computer
          .refused
          .iter()
          .chain(&android.refused)
          .chain(&plan.refused)
          .cloned()
          .collect(),
        Status::Unread { .. } => std::mem::take(&mut self.unread).into_values().collect(),
        _ => BTreeSet::new(),
      };
      self.dirty |= !known.is_empty();
      record.told.extend(known);
    }
    if !(trust.computer && trust.android) {
      record.keep_proven(&computer, &android);
      if !trust.computer {
        // The history is that of another folder.
        record.past.clear();
      }
    }
    record.identity = identity;
    self.settle_dirs(record, &computer, &android);
    let quiet = plan.is_quiet();
    let refused: Vec<String> = computer
      .refused
      .iter()
      .chain(&android.refused)
      .chain(&plan.refused)
      .filter(|name| !record.told.contains(*name))
      .cloned()
      .collect();
    if !quiet {
      self.carry_out(&root, plan, record)?;
    }
    // Android has no mark of this record yet, or an old one.
    if !quiet || !trust.android {
      self.commit(record, path)?;
    } else if self.dirty {
      self.dirty = false;
      if let Err(e) = record.save(&self.record_file) {
        log::warn!("{e}");
      }
    }

    self.unread.retain(|key, name| {
      !record.told.contains(name)
        && (computer.files.contains_key(key) || android.files.contains_key(key))
    });
    let unread: Vec<String> = self.unread.values().cloned().collect();
    self.show(if full > 0 {
      Status::Full { count: full }
    } else if !refused.is_empty() {
      Status::names(&refused)
    } else if !unread.is_empty() {
      Status::unread(&unread)
    } else {
      Status::Idle
    });
    if self.host_unwatched || self.guest_unwatched {
      self.look_again(UNWATCHED);
    }
    Ok(())
  }

  // -- connections ---------------------------------------------------------

  fn connect(&mut self) -> Io<()> {
    if self.session.is_some() {
      return Ok(());
    }
    let go_on = || self.link.go_on();
    if !guest::prepare(&self.serial, &go_on)? {
      return Err(io::Error::other("Android's storage is not ready"));
    }
    let (sdk, ahead) = guest::facts(&self.serial, now(), &go_on)?;
    self.session = Some(Session {
      files: Files::open(&self.serial, &go_on)?,
      sdk,
      ahead,
      watch: None,
    });
    Ok(())
  }

  /// A file service that works, after a [`Fault`] ended the last one.
  pub(super) fn reopen(&mut self) -> Io<()> {
    let files = Files::open(&self.serial, &|| self.link.go_on())?;
    if let Some(session) = &mut self.session {
      session.files = files;
    }
    Ok(())
  }

  pub(super) fn files(&mut self) -> Io<(&mut Files, Link)> {
    let link = self.link.clone();
    match &mut self.session {
      Some(session) => Ok((&mut session.files, link)),
      None => Err(io::Error::other("no connection")),
    }
  }

  pub(super) fn command(&self, commands: impl IntoIterator<Item = String>) -> Io<()> {
    guest::run(&self.serial, commands, &|| self.link.go_on())
  }

  pub(super) fn stat(&mut self, rels: &[String]) -> Io<Vec<Option<Stat>>> {
    let paths: Vec<String> = rels.iter().map(|rel| guest::at(rel)).collect();
    let (files, link) = self.files()?;
    let nodes = files.stat(&paths, &|| link.go_on())?;
    Ok(
      nodes
        .into_iter()
        .map(|node| {
          node.filter(|node| node.file).map(|node| Stat {
            size: node.size,
            time: node.time,
          })
        })
        .collect(),
    )
  }

  /// The mark that Android has, and the folder it is for.
  pub(super) fn mark(&mut self) -> Io<Option<(String, String)>> {
    let path = guest::mark_file();
    let (files, link) = self.files()?;
    let go_on = || link.go_on();
    if files
      .stat(std::slice::from_ref(&path), &go_on)?
      .iter()
      .all(Option::is_none)
    {
      return Ok(None);
    }
    let mut text = Vec::new();
    match files.receive(&path, &mut text, &mut |_| {}, &go_on) {
      Ok(_) => {}
      Err(Fault::Refused(why)) => {
        self.reopen()?;
        return Err(io::Error::other(why));
      }
      Err(Fault::Computer(e) | Fault::Lost(e)) => return Err(e),
    }
    let text = String::from_utf8_lossy(&text).into_owned();
    let mut words = text.split_whitespace();
    Ok(match (words.next(), words.next()) {
      (Some(mark), Some(owner)) => Some((mark.to_string(), owner.to_string())),
      _ => None,
    })
  }

  /// Write the common state down, first in Android. When EmuFleet is killed
  /// in between, the marks differ and nothing is deleted at the next start.
  pub(super) fn commit(&mut self, record: &mut Record, path: &str) -> Io<()> {
    let mark = uuid::Uuid::new_v4().simple().to_string();
    let text = format!("{mark} {}\n", owner_of(path));
    let (files, link) = self.files()?;
    let go_on = || link.go_on();
    let sent = files
      .send(
        &guest::mark_file(),
        now(),
        &mut text.as_bytes(),
        &mut |_| {},
        &go_on,
      )
      .and_then(|_| files.sent(&go_on));
    match sent {
      Ok(()) => {}
      Err(Fault::Refused(why)) => return Err(io::Error::other(why)),
      Err(Fault::Computer(e) | Fault::Lost(e)) => return Err(e),
    }
    record.mark = mark;
    self.committed = Instant::now();
    self.dirty = false;
    record.save(&self.record_file).map_err(io::Error::other)
  }

  fn watch_computer(&mut self, root: &Path, identity: &str) {
    if self.host_unwatched
      || self
        .host_watch
        .as_ref()
        .is_some_and(|(watched, _)| watched == identity)
    {
      return;
    }
    self.host_watch = None;
    match watch::computer(root, self.sender.clone()) {
      Ok(watcher) => {
        self.host_watch = Some((identity.to_string(), watcher));
        // What changed before the watch began is seen in one more round.
        self.look_again(DEBOUNCE);
      }
      Err(e) => {
        log::warn!(
          "the folder of {} cannot be watched and is read every {} s: {e}",
          self.link.device_id(),
          UNWATCHED.as_secs()
        );
        self.host_unwatched = true;
      }
    }
  }

  fn watch_android(&mut self, tree: &Tree) -> Io<()> {
    if self.guest_unwatched {
      return Ok(());
    }
    let link = self.link.clone();
    let sender = self.sender.clone();
    let Some(session) = &mut self.session else {
      return Ok(());
    };
    if session
      .watch
      .as_ref()
      .is_some_and(|watch| watch.covers(tree))
    {
      return Ok(());
    }
    session.watch = None;
    session.watch = watch::Android::start(&self.serial, tree, sender, &|| link.go_on())?;
    // The watch says when it works, and a round follows then.
    if session.watch.is_none() {
      self.look_again(UNWATCHED);
    }
    Ok(())
  }

  // -- what a round leaves out ----------------------------------------------

  /// Leave files alone that are still being written, or that failed.
  fn hold_back(&mut self, computer: &mut Tree, android: &mut Tree, record: &Record, ahead: i64) {
    let now_at = Instant::now();
    let calm = self
      .seen
      .at
      .is_some_and(|at| now_at.duration_since(at) >= SETTLE - DEBOUNCE / 2);
    let clock = now();
    let mut held = Vec::new();
    let mut check = |files: &BTreeMap<String, Entry>,
                     before: &HashMap<String, Stat>,
                     known: &dyn Fn(&Common) -> Stat,
                     age: &dyn Fn(i64) -> i64| {
      for (key, entry) in files {
        let stat = entry.stat();
        if record
          .files
          .get(key)
          .is_some_and(|common| known(common) == stat)
        {
          continue;
        }
        let whole = age(entry.time).abs() > FRESH_SECS || (calm && before.get(key) == Some(&stat));
        if !whole {
          held.push(key.clone());
        }
      }
    };
    check(
      &computer.files,
      &self.seen.computer,
      &|common| common.computer,
      &|time| clock - time.div_euclid(1_000_000_000),
    );
    check(
      &android.files,
      &self.seen.android,
      &|common| common.android,
      &|time| clock + ahead - time,
    );
    if self.seen.at.is_none() || calm {
      let stats = |tree: &Tree| {
        tree
          .files
          .iter()
          .map(|(key, entry)| (key.clone(), entry.stat()))
          .collect()
      };
      self.seen = Seen {
        at: Some(now_at),
        computer: stats(computer),
        android: stats(android),
      };
    }
    if !held.is_empty() {
      self.look_again(SETTLE);
    }

    self
      .later
      .retain(|key, _| computer.files.contains_key(key) || android.files.contains_key(key));
    for (key, (until, _)) in &self.later {
      if *until > now_at {
        held.push(key.clone());
        self.due = self.due.min(*until);
      }
    }
    for key in held {
      computer.closed.push(key);
    }
  }

  /// Deletions wait until no new one came for [`MISSING`]. Android can delete
  /// a whole folder file by file, and the last to go is then our own mark.
  fn hold_deletions(&mut self, plan: &mut Plan) {
    let now = Instant::now();
    let going: BTreeSet<&str> = plan
      .delete_android
      .iter()
      .chain(&plan.trash_computer)
      .map(|removal| removal.key.as_str())
      .collect();
    self.missing.retain(|key, _| going.contains(key.as_str()));
    for key in going {
      self.missing.entry(key.to_string()).or_insert(now);
    }
    let newest = self.missing.values().max();
    if newest.is_some_and(|since| now.duration_since(*since) < MISSING) {
      plan.delete_android.clear();
      plan.trash_computer.clear();
      plan.rmdir_android.clear();
      plan.rmdir_computer.clear();
      self.look_again(MISSING);
    }
  }

  fn settle_dirs(&mut self, record: &mut Record, computer: &Tree, android: &Tree) {
    let dirs: BTreeSet<String> = computer
      .dirs
      .keys()
      .filter(|key| android.dirs.contains_key(*key) || record.dirs.contains(*key))
      .chain(android.dirs.keys().filter(|key| record.dirs.contains(*key)))
      .chain(
        // Nothing is known about a part that could not be read.
        record
          .dirs
          .iter()
          .filter(|key| computer.is_closed(key) || android.is_closed(key)),
      )
      .cloned()
      .collect();
    if dirs != record.dirs {
      record.dirs = dirs;
      self.dirty = true;
    }
  }

  /// A file that cannot be copied. It gets its next try much later.
  pub(super) fn failed(&mut self, key: &str) {
    self.postpone(key, RETRY, LONGEST_RETRY);
  }

  /// A file that changed while it was copied. It gets its next try soon.
  pub(super) fn changed(&mut self, key: &str) {
    self.postpone(key, AGAIN, LONGEST_AGAIN);
  }

  fn postpone(&mut self, key: &str, first: Duration, longest: Duration) {
    let wait = self
      .later
      .get(key)
      .map_or(first, |(_, wait)| (*wait * 2).clamp(first, longest));
    self
      .later
      .insert(key.to_string(), (Instant::now() + wait, wait));
    self.look_again(wait);
  }

  /// Compare contents, for files that only differ in their time.
  fn compare(
    &mut self,
    root: &Path,
    computer: &Tree,
    android: &Tree,
    keys: &[String],
  ) -> Io<Verdicts> {
    let mut verdicts = Verdicts::default();
    for key in keys {
      let (Some(here), Some(there)) = (computer.files.get(key), android.files.get(key)) else {
        continue;
      };
      let there = wire::shell(&self.serial, &guest::digest(&there.rel), &|| {
        self.link.go_on()
      })?;
      let there = there.split_whitespace().next().unwrap_or_default();
      let here = match self.digest(&host::at(root, &here.rel)) {
        Ok(digest) => digest,
        Err(_) => {
          self.link.go_on()?;
          self.failed(key);
          continue;
        }
      };
      if there.len() != here.len() {
        self.failed(key);
      } else if there == here {
        verdicts.same.insert(key.clone());
      } else {
        verdicts.different.insert(key.clone());
      }
    }
    Ok(verdicts)
  }

  fn digest(&self, path: &Path) -> Io<String> {
    use std::io::Read;
    let mut file = File::open(path)?;
    let mut hasher = Sha256::new();
    let mut piece = vec![0u8; 256 * 1024];
    loop {
      self.link.go_on()?;
      let read = file.read(&mut piece)?;
      if read == 0 {
        break;
      }
      hasher.update(&piece[..read]);
    }
    Ok(
      hasher
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect(),
    )
  }
}

fn now() -> i64 {
  SystemTime::now()
    .duration_since(UNIX_EPOCH)
    .map_or(0, |since| i64::try_from(since.as_secs()).unwrap_or(0))
}

/// Which folder a mark in Android is for. The path itself could name the
/// user, and each app can read the mark.
fn owner_of(path: &str) -> String {
  short_digest(path)
}

pub fn short_digest(text: &str) -> String {
  Sha256::digest(text.as_bytes())
    .iter()
    .take(8)
    .map(|byte| format!("{byte:02x}"))
    .collect()
}

/// Leave out files that do not fit, and say how many.
fn leave_out(copies: &mut Vec<Copy>, mut room: u64) -> usize {
  let all = copies.len();
  copies.retain(|copy| {
    let fits = copy.from.size <= room;
    if fits {
      room -= copy.from.size;
    }
    fits
  });
  all - copies.len()
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::folder::names;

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
    }
  }

  #[test]
  fn what_does_not_fit_stays_out_and_is_counted() {
    let mut copies = vec![copy("a", 10), copy("big", 100), copy("c", 10)];
    assert_eq!(leave_out(&mut copies, 25), 1);
    let left: Vec<_> = copies.iter().map(|copy| copy.key.as_str()).collect();
    assert_eq!(left, ["a", "c"]);
  }

  #[test]
  fn the_mark_does_not_tell_the_path() {
    let owner = owner_of("/home/someone/Photos");
    assert_eq!(owner.len(), 16);
    assert!(!owner.contains("someone"));
    assert_ne!(owner, owner_of("/home/someone/Films"));
  }
}
