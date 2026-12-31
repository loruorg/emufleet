//! Keeps one emulator and its folder the same while the emulator runs: one
//! thread that sleeps until a side changes.

use super::guest::{self, RESERVE};
use super::host::{self, Part, Unreadable};
use super::names;
use super::plan::{self, Copy, Plan, Removal, Trust, Verdicts};
use super::record::{self, Common, Record, Stat};
use super::state::Status;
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
/// How often the record is written during a long copy.
const COMMIT: Duration = Duration::from_secs(3);
/// A shorter copy is not worth a message.
const SHOW: Duration = Duration::from_millis(700);
/// After this many watches that ended at once, there is no watch.
const MAX_STILLBORN: usize = 3;
const RETRY: Duration = Duration::from_secs(30);
const LONGEST_RETRY: Duration = Duration::from_secs(600);

/// The first copy asks when the folder is larger than this.
const LARGE: u64 = 5_000_000_000;
/// Below this the free space is not asked for.
const SMALL: u64 = 16 * 1024 * 1024;
const BATCH_FILES: usize = 200;
const BATCH_BYTES: u64 = 32 * 1024 * 1024;

type Io<T> = io::Result<T>;

/// The connections to one emulator.
struct Session {
  files: Files,
  sdk: u32,
  /// Seconds that Android's clock is ahead.
  ahead: i64,
  watch: Option<watch::Android>,
}

/// Files seen in the last look, to know which ones are still being written.
#[derive(Default)]
struct Seen {
  at: Option<Instant>,
  computer: HashMap<String, Stat>,
  android: HashMap<String, Stat>,
}

/// How far a round of copies is.
struct Progress {
  since: Instant,
  done: usize,
  total: usize,
  bytes: u64,
  total_bytes: u64,
  told: Option<Instant>,
}

pub struct Worker {
  link: Link,
  serial: Serial,
  signals: Receiver<Signal>,
  sender: Sender<Signal>,
  record_file: PathBuf,
  session: Option<Session>,
  host_watch: Option<notify::RecommendedWatcher>,
  host_unwatched: bool,
  guest_unwatched: bool,
  /// Watches in Android that ended at once.
  stillborn: usize,
  seen: Seen,
  /// Files that are gone, since when.
  missing: HashMap<String, Instant>,
  /// Files that failed, and when they get their next try.
  later: HashMap<String, (Instant, Duration)>,
  unread: BTreeSet<String>,
  due: Instant,
  /// The user said yes to the present question.
  confirmed: bool,
  progress: Option<Progress>,
  committed: Instant,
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
      unread: BTreeSet::new(),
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
          self.session = None;
          self.progress = None;
          self.due = Instant::now() + LOOK;
        }
      }
      if manager::leave(&self.link, &self.signals) {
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
    self.watch_computer(&root);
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
        Status::Unread { .. } => std::mem::take(&mut self.unread),
        _ => BTreeSet::new(),
      };
      self.dirty |= !known.is_empty();
      record.told.extend(known);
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

    self.unread.retain(|name| !record.told.contains(name));
    let unread: Vec<String> = self.unread.iter().cloned().collect();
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
  fn reopen(&mut self) -> Io<()> {
    let files = Files::open(&self.serial, &|| self.link.go_on())?;
    if let Some(session) = &mut self.session {
      session.files = files;
    }
    Ok(())
  }

  fn files(&mut self) -> Io<(&mut Files, Link)> {
    let link = self.link.clone();
    match &mut self.session {
      Some(session) => Ok((&mut session.files, link)),
      None => Err(io::Error::other("no connection")),
    }
  }

  fn command(&self, commands: impl IntoIterator<Item = String>) -> Io<()> {
    guest::run(&self.serial, commands, &|| self.link.go_on())
  }

  fn stat(&mut self, rels: &[String]) -> Io<Vec<Option<Stat>>> {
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
  fn mark(&mut self) -> Io<Option<(String, String)>> {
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
  fn commit(&mut self, record: &mut Record, path: &str) -> Io<()> {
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

  fn watch_computer(&mut self, root: &Path) {
    if self.host_watch.is_some() || self.host_unwatched {
      return;
    }
    match watch::computer(root, self.sender.clone()) {
      Ok(watcher) => {
        self.host_watch = Some(watcher);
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
    let wait = if session.watch.is_some() {
      SETTLE
    } else {
      UNWATCHED
    };
    self.look_again(wait);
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

  /// A deletion waits until the file was missing for [`MISSING`].
  fn hold_deletions(&mut self, plan: &mut Plan) {
    let now = Instant::now();
    let going: Vec<String> = plan
      .delete_android
      .iter()
      .chain(&plan.trash_computer)
      .map(|removal| removal.key.clone())
      .collect();
    self.missing.retain(|key, _| going.contains(key));
    let mut held = false;
    let mut ripe = |removal: &Removal| {
      let since = *self.missing.entry(removal.key.clone()).or_insert(now);
      let ripe = now.duration_since(since) >= MISSING;
      held |= !ripe;
      ripe
    };
    plan.delete_android.retain(&mut ripe);
    plan.trash_computer.retain(&mut ripe);
    if held {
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

  fn failed(&mut self, key: &str) {
    let wait = self
      .later
      .get(key)
      .map_or(RETRY, |(_, wait)| (*wait * 2).min(LONGEST_RETRY));
    self
      .later
      .insert(key.to_string(), (Instant::now() + wait, wait));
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

  // -- steps ---------------------------------------------------------------

  fn carry_out(&mut self, root: &Path, plan: Plan, record: &mut Record) -> Io<()> {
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

    for key in &plan.forget {
      record.forget(key);
    }
    for (key, common) in &plan.adopt {
      record.keep(key, *common);
    }

    let mut commands = Vec::new();
    for (entry, to) in &plan.aside_android {
      commands.push(guest::rename(&entry.rel, to));
    }
    for rel in &plan.dirs_android {
      commands.push(guest::make_dir(rel));
    }
    for step in &plan.move_android {
      commands.push(guest::rename(&step.from.rel, &step.to));
    }
    self.command(commands)?;
    for (entry, to) in &plan.aside_computer {
      let (from, to) = (host::at(root, &entry.rel), host::at(root, to));
      if host::look(&from)? == Some((entry.size, entry.time)) && host::look(&to)?.is_none() {
        std::fs::rename(from, to)?;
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
          record.keep(&step.key, Common { computer, android });
        }
        _ => {
          self.failed(&step.key);
          self.failed(&step.was);
        }
      }
    }
    for step in &plan.move_computer {
      let (from, to) = (host::at(root, &step.from.rel), host::at(root, &step.to));
      let dir = step.to.rsplit_once('/').map_or("", |(dir, _)| dir);
      let moved = host::make_dirs(root, dir).and_then(|()| {
        if host::look(&from)? != Some((step.from.size, step.from.time))
          || host::look(&to)?.is_some()
        {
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
            },
          );
        }
        _ => {
          self.failed(&step.key);
          self.failed(&step.was);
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
            },
          );
          self.later.remove(&copy.key);
        }
        _ => self.failed(&copy.key),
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
            self.unread.insert(copy.from.rel.clone());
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
          self.reopen()?;
        }
        Err(Fault::Computer(_)) if one_by_one => {
          self.unread.insert(copy.from.rel.clone());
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
      match self.receive(root, &copy)? {
        Some(computer) => {
          record.keep(
            &copy.key,
            Common {
              computer,
              android: copy.from.stat(),
            },
          );
          self.later.remove(&copy.key);
        }
        None => self.failed(&copy.key),
      }
      self.step(1);
      self.commit_now_and_then(record)?;
    }
    Ok(())
  }

  /// Bring one file to the computer. `None` when it did not work this time.
  fn receive(&mut self, root: &Path, copy: &Copy) -> Io<Option<Stat>> {
    let target = host::at(root, &copy.to);
    let part = host::make_dirs(root, parent(&copy.to)).and_then(|()| Part::beside(&target));
    let mut part = match part {
      Ok(part) => part,
      Err(e) => {
        log::info!("a file could not be made on the computer: {e}");
        self.unread.insert(copy.to.clone());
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
        self.unread.insert(copy.to.clone());
        self.reopen()?;
        return Ok(None);
      }
    }
    if self.stat(std::slice::from_ref(&copy.from.rel))? != [Some(copy.from.stat())] {
      return Ok(None);
    }
    let expected = copy.replaces.map(|stat| (stat.size, stat.time));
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
        self.unread.insert(copy.to.clone());
        Ok(None)
      }
    }
  }

  fn commit_now_and_then(&mut self, record: &mut Record) -> Io<()> {
    if self.committed.elapsed() < COMMIT {
      return Ok(());
    }
    let path = record.path.clone();
    self.commit(record, &path)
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
    let now = self.stat(&rels)?;
    let going: Vec<&Removal> = gone
      .into_iter()
      .zip(now)
      .filter(|(removal, stat)| *stat == Some(removal.entry.stat()))
      .map(|(removal, _)| removal)
      .collect();
    self.command(
      going
        .iter()
        .map(|removal| guest::remove(&removal.entry.rel))
        .chain(dirs.iter().map(|rel| guest::remove_dir(rel))),
    )?;
    for removal in going {
      record.forget(&removal.key);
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
          // It is never deleted for good. Android gets it back.
          log::warn!("a file did not go to the trash and stays: {e}");
          record.files.remove(&key);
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
  fn clear_out(&mut self, old: &Record) -> Io<()> {
    let root = PathBuf::from(&old.path);
    let link = self.link.clone();
    let go_on = || link.go_on();
    let Some(session) = &mut self.session else {
      return Err(io::Error::other("no connection"));
    };
    session.watch = None;
    let tree = guest::walk(&mut session.files, &go_on)?;
    let mut commands = Vec::new();
    for (key, entry) in &tree.files {
      let copy = old.files.get(key).is_some_and(|common| {
        common.android == entry.stat()
          && host::look(&host::at(&root, &entry.rel)).ok().flatten()
            == Some((common.computer.size, common.computer.time))
      });
      if copy {
        commands.push(guest::remove(&entry.rel));
      }
    }
    for rel in tree.dirs.values().rev() {
      commands.push(guest::remove_dir(rel));
    }
    self.command(commands)?;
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

fn now() -> i64 {
  SystemTime::now()
    .duration_since(UNIX_EPOCH)
    .map_or(0, |since| i64::try_from(since.as_secs()).unwrap_or(0))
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

/// Which folder a mark in Android is for. The path itself could name the
/// user, and each app can read the mark.
fn owner_of(path: &str) -> String {
  short_digest(path)
}

fn short_digest(text: &str) -> String {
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
  fn files_of_one_folder_wait_together_and_replacements_alone() {
    let new = copy("My photos/ü 1.png", 1);
    let other = copy("My photos/2.png", 1);
    assert_eq!(parent(&waiting(0, &new)), parent(&waiting(7, &other)));
    assert!(waiting(0, &new).ends_with("/ü 1.png"));
    let mut over = copy("a", 1);
    over.replaces = Some(Stat { size: 1, time: 1 });
    assert_eq!(waiting(3, &over), format!("{}/3", guest::part_dir()));
  }

  #[test]
  fn the_mark_does_not_tell_the_path() {
    let owner = owner_of("/home/someone/Photos");
    assert_eq!(owner.len(), 16);
    assert!(!owner.contains("someone"));
    assert_ne!(owner, owner_of("/home/someone/Films"));
  }
}
