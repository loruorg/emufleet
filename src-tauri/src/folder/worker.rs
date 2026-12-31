//! Keeps one emulator and its folder the same while the emulator runs: one
//! thread that sleeps until a side changes.

use super::flush::{self, Flush, Fresh};
use super::guest::{self, RESERVE};
use super::host::{self, Unreadable};
use super::names;
use super::plan::{self, Copy, Plan, Trust, Verdicts};
use super::record::{self, Common, Record, Stat};
use super::state::{Answer, Status};
use super::steps::{Progress, SAME_SECOND};
use super::tree::{Entry, Tree};
use super::watch::{self, Signal};
use super::wire::{Fault, Files};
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
/// How long the folder is calm before the record is written.
const CALM: Duration = Duration::from_secs(2);
/// How often it is written during a long copy.
const LONG_COPY: Duration = Duration::from_secs(30);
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
  pub(super) ahead: i64,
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
  /// What the user said to the present question.
  answer: Option<Answer>,
  /// Both sides knew the last common state when this round began.
  pub(super) trusted: bool,
  /// Files that the record calls known since the last flush began.
  pub(super) fresh: Fresh,
  flush: Option<Flush>,
  /// The record in memory has more than the last flush.
  unwritten: bool,
  /// When the record changed last, and when the last flush began.
  changed_at: Instant,
  flushed_at: Instant,
  /// The mark in Android that belongs to the record in memory. `None` with a
  /// new connection, when only the record on the disk counts.
  current: Option<String>,
  pub(super) progress: Option<Progress>,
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
      answer: None,
      trusted: false,
      fresh: Vec::new(),
      flush: None,
      unwritten: false,
      changed_at: Instant::now(),
      flushed_at: Instant::now(),
      current: None,
      progress: None,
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
          self.end_flush();
          manager::detach(&self.record_file);
          break;
        };
        if self.link.rest.is_asked() {
          self.hang_up(&mut record);
          self.link.rest.answer();
          self.wait(Instant::now() + LOOK);
          self.due = Instant::now();
          continue;
        }
        if self.link.is_paused() {
          self.wait(Instant::now() + LOOK);
          continue;
        }
        if let Some(known) = &mut record
          && let Err(e) = self.collect_flush(known)
        {
          self.waits_for(&e);
          self.hang_up(&mut record);
          self.look_again(LOOK);
        }
        if Instant::now() < self.due {
          if let Some(record) = &record
            && self.changed_at.elapsed() >= CALM
          {
            self.write_down(record);
          }
          self.wait(self.due);
          continue;
        }
        self.due = Instant::now() + SAFETY;
        if let Err(e) = self.round(&path, &mut record) {
          self.waits_for(&e);
          if self.progress.take().is_some() {
            self.show(Status::Idle);
          }
          self.hang_up(&mut record);
          self.due = Instant::now() + LOOK;
        }
      }
      self.hang_up(&mut record);
      if manager::leave(&self.link, &self.signals) {
        self.link.rest.answer();
        return;
      }
      record = Record::load(&self.record_file);
      self.due = Instant::now();
    }
  }

  /// Say once in the log what holds the folder up. A stop, a pause and a change
  /// of the setting end a round, too.
  fn waits_for(&mut self, error: &io::Error) {
    let trouble = error.to_string();
    if self.link.go_on().is_ok() && trouble != self.trouble {
      log::info!("the folder of {} waits: {trouble}", self.link.device_id());
      self.trouble = trouble;
    }
  }

  /// Close all connections. What the record in memory has beyond the one on
  /// the disk is not proven any more: Android may come back as it was before.
  fn hang_up(&mut self, record: &mut Option<Record>) {
    self.session = None;
    self.current = None;
    if let Some(flush) = self.flush.take() {
      flush.hang_up();
    }
    *record = Record::load(&self.record_file);
    self.fresh.clear();
    self.unwritten = false;
  }

  /// End the flush, so that it does not write to the record after this. The
  /// next one has its files again.
  fn end_flush(&mut self) {
    if let Some(flush) = self.flush.take() {
      let ended = flush.cancel();
      self.fresh.extend(ended.fresh);
      if ended.mark.is_some() {
        self.current = ended.mark;
      }
    }
  }

  /// Change the record on the disk at once, and the one in memory with it. The
  /// one in memory must not go to the disk like this: it runs ahead.
  pub(super) fn amend(&mut self, record: &mut Record, change: impl Fn(&mut Record)) -> Io<()> {
    self.end_flush();
    change(record);
    self.note_change();
    match Record::load(&self.record_file) {
      Some(mut written) => {
        change(&mut written);
        written.save(&self.record_file).map_err(io::Error::other)
      }
      None => Ok(()),
    }
  }

  pub(super) fn note_change(&mut self) {
    self.unwritten = true;
    self.changed_at = Instant::now();
  }

  /// Begin to write the record down, when there is something new in it.
  fn write_down(&mut self, record: &Record) {
    if !self.unwritten || self.flush.is_some() || self.current.is_none() {
      return;
    }
    self.start_flush(record);
  }

  fn start_flush(&mut self, record: &Record) {
    let job = flush::Job {
      link: self.link.clone(),
      serial: self.serial.clone(),
      record: record.clone(),
      file: self.record_file.clone(),
      owner: owner_of(&record.path),
      from: self.current.as_ref().unwrap_or(&record.mark).clone(),
      fresh: std::mem::take(&mut self.fresh),
      done: self.sender.clone(),
    };
    self.flushed_at = Instant::now();
    match Flush::start(job) {
      Ok(flush) => {
        self.flush = Some(flush);
        self.unwritten = false;
      }
      Err(e) => log::warn!("the record of a folder cannot be written: {e}"),
    }
  }

  /// Take over what a flush has done.
  fn collect_flush(&mut self, record: &mut Record) -> Io<()> {
    let Some(flush) = self.flush.take_if(|flush| flush.is_done()) else {
      return Ok(());
    };
    let mark = flush.mark().to_string();
    self.fresh.extend(flush.finish()?);
    record.mark.clone_from(&mark);
    self.current = Some(mark);
    Ok(())
  }

  /// The same in the middle of a long copy.
  pub(super) fn flush_now_and_then(&mut self, record: &mut Record) -> Io<()> {
    self.collect_flush(record)?;
    if self.trusted && self.flush.is_none() && self.flushed_at.elapsed() >= LONG_COPY {
      self.start_flush(record);
    }
    Ok(())
  }

  /// Android has the mark of the state that the record has.
  pub(super) fn is_ours(&self, mark: &str, record: &Record) -> bool {
    self
      .flush
      .as_ref()
      .is_some_and(|flush| flush.mark() == mark)
      || self.current.as_deref().map_or_else(
        || !record.mark.is_empty() && record.mark == mark,
        |current| current == mark,
      )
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
      // The loop collects it.
      Signal::Flushed => {}
      Signal::Answer(answer) => {
        self.answer = Some(answer);
        self.later.clear();
        self.due = Instant::now();
      }
    }
  }

  pub(super) fn look_again(&mut self, after: Duration) {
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
      if let Some(old) = record.as_mut() {
        self.clear_out(old)?;
      }
      self.end_flush();
      record::remove(&self.record_file);
      self.hang_up(record);
      self.seen = Seen::default();
      self.unread.clear();
      self.host_watch = None;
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
    let answer = self.answer.take();
    let confirmed = answer == Some(Answer::Yes);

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
    self.watch_staying(record, &computer, &android, mark.is_none());
    let mut trust = Trust {
      computer: record.identity == identity,
      android: mark
        .as_ref()
        .is_some_and(|(mark, _)| self.is_ours(mark, record)),
    };

    if plan::is_suddenly_empty(&computer, record) {
      match answer {
        None => {
          if !record.emptied {
            // Before anything else comes into the folder.
            self.amend(record, Record::doubt_empty)?;
          }
          self.show(Status::Empty);
          return Ok(());
        }
        Some(Answer::Yes) => {
          trust = Trust {
            computer: false,
            android: false,
          };
        }
        Some(Answer::Delete) => {
          record.empty_on_purpose = true;
          record.identity.clone_from(&identity);
          trust.computer = true;
        }
      }
      record.emptied = false;
      self.note_change();
    } else if !computer.files.is_empty() && (record.emptied || record.empty_on_purpose) {
      record.emptied = false;
      record.empty_on_purpose = false;
      self.note_change();
    }
    self.trusted = trust.computer && trust.android;

    self.watch_android(&android)?;
    let mut waits = self.hold_back(&mut computer, &mut android, record, ahead);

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
    if plan.asks() {
      let verdicts = self.compare(&root, &computer, &android, &plan)?;
      plan = plan::plan(
        &computer, &android, record, trust, &verdicts, windows, ahead,
      );
      // A file that could not be read is looked at in a later round.
      waits |= plan.asks();
      plan.compare.clear();
      plan.maybe_android.clear();
      plan.maybe_computer.clear();
    }
    waits |= self.hold_deletions(&mut plan);

    let mut full = 0;
    let bytes = plan.bytes_to_android();
    if bytes > SMALL {
      let free = guest::free(&self.serial, &|| self.link.go_on())?;
      let mut room = free.saturating_sub(RESERVE);
      if !record.agreed && !confirmed && (bytes > LARGE || bytes > room) {
        self.show(Status::Large { bytes, free });
        return Ok(());
      }
      record.agreed |= confirmed;
      if bytes > room {
        // As with each trash: it gives its space back when that is needed.
        self.command([guest::drop_gone()])?;
        room = guest::free(&self.serial, &|| self.link.go_on())?.saturating_sub(RESERVE);
      }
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
        Status::Staying { .. } => staying_names(record).into_iter().collect(),
        _ => BTreeSet::new(),
      };
      self.note_change();
      record.told.extend(known);
    }
    if !self.trusted {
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
    // Without trust, a part of the work that waits needs the doubt again in
    // the next round. A new mark would end it.
    if self.trusted || !waits {
      if !trust.android {
        // From here on the record in memory is what Android has.
        self.end_flush();
        self.current = Some(self.write_mark(path)?);
        self.note_change();
      } else if self.current.is_none() {
        self.current = mark.map(|(mark, _)| mark);
      }
    }

    self.unread.retain(|key, name| {
      !record.told.contains(name)
        && (computer.files.contains_key(key) || android.files.contains_key(key))
    });
    let unread: Vec<String> = self.unread.values().cloned().collect();
    let staying: Vec<String> = staying_names(record)
      .into_iter()
      .filter(|name| !record.told.contains(name))
      .collect();
    self.show(if full > 0 {
      Status::Full { count: full }
    } else if !refused.is_empty() {
      Status::names(&refused)
    } else if !unread.is_empty() {
      Status::unread(&unread)
    } else if !staying.is_empty() {
      Status::staying(&staying)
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

  /// Give Android a mark for the state that is in memory only.
  fn write_mark(&mut self, path: &str) -> Io<String> {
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
      Ok(()) => Ok(mark),
      Err(Fault::Refused(why)) => Err(io::Error::other(why)),
      Err(Fault::Computer(e) | Fault::Lost(e)) => Err(e),
    }
  }

  /// Files that stay here although Android deleted them, as long as they are
  /// the same. A new or wiped Android gets them again.
  fn watch_staying(&mut self, record: &mut Record, computer: &Tree, android: &Tree, wiped: bool) {
    let before = record.staying.len();
    record.staying.retain(|key, staying| {
      !wiped
        && !android.files.contains_key(key)
        && (computer.is_closed(key)
          || computer
            .files
            .get(key)
            .is_some_and(|entry| entry.stat() == staying.version))
    });
    if record.staying.len() != before {
      self.note_change();
    }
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

  /// Leave files alone that are still being written, or that failed. True when
  /// some are still being written.
  fn hold_back(
    &mut self,
    computer: &mut Tree,
    android: &mut Tree,
    record: &Record,
    ahead: i64,
  ) -> bool {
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
    // Copied in the second in which it was written: its next look comes when
    // that second is over.
    held.extend(
      android
        .files
        .iter()
        .filter(|(key, entry)| {
          clock + ahead - entry.time <= SAME_SECOND
            && record
              .files
              .get(*key)
              .is_some_and(|common| common.again && common.android == entry.stat())
        })
        .map(|(key, _)| key.clone()),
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
    let waits = !held.is_empty();
    if waits {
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
    waits
  }

  /// Deletions wait until no new one came for [`MISSING`]. Android can delete
  /// a whole folder file by file, and the last to go is then our own mark.
  /// True when they wait.
  fn hold_deletions(&mut self, plan: &mut Plan) -> bool {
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
    let waits = newest.is_some_and(|since| now.duration_since(*since) < MISSING);
    if waits {
      plan.delete_android.clear();
      plan.trash_computer.clear();
      plan.rmdir_android.clear();
      plan.rmdir_computer.clear();
      self.look_again(MISSING);
    }
    waits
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
      self.note_change();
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

  /// Compare contents, where size and time cannot tell.
  fn compare(&mut self, root: &Path, computer: &Tree, android: &Tree, plan: &Plan) -> Io<Verdicts> {
    // One row for each question: the key that a failure holds back, and the
    // paths on the computer and in Android.
    let mut here: Vec<&str> = Vec::new();
    let mut there: Vec<&str> = Vec::new();
    for key in &plan.compare {
      if let (Some(c), Some(a)) = (computer.files.get(key), android.files.get(key)) {
        here.push(&c.rel);
        there.push(&a.rel);
      }
    }
    for maybe in &plan.maybe_android {
      here.push(&maybe.new);
      there.push(&maybe.old);
    }
    for maybe in &plan.maybe_computer {
      here.push(&maybe.old);
      there.push(&maybe.new);
    }

    let size = |rel: &str| {
      android
        .files
        .get(&names::key(rel))
        .map_or(0, |entry| entry.size)
    };
    let in_android = guest::digests(
      &self.serial,
      there.iter().map(|rel| (*rel, size(rel))),
      &|| self.link.go_on(),
    )?;
    let mut on_computer: HashMap<&str, String> = HashMap::new();
    for rel in here {
      match self.digest(&host::at(root, rel)) {
        Ok(digest) => {
          on_computer.insert(rel, digest);
        }
        // It is looked at in a later round.
        Err(_) => self.link.go_on()?,
      }
    }
    let same = |c: &str, a: &str| Some(on_computer.get(c)? == in_android.get(a)?);

    let mut verdicts = Verdicts::default();
    for key in &plan.compare {
      let (Some(c), Some(a)) = (computer.files.get(key), android.files.get(key)) else {
        continue;
      };
      match same(&c.rel, &a.rel) {
        Some(true) => verdicts.same.insert(key.clone()),
        Some(false) => verdicts.different.insert(key.clone()),
        None => {
          self.failed(key);
          false
        }
      };
    }
    let maybe = plan
      .maybe_android
      .iter()
      .map(|maybe| (maybe, same(&maybe.new, &maybe.old)))
      .chain(
        plan
          .maybe_computer
          .iter()
          .map(|maybe| (maybe, same(&maybe.old, &maybe.new))),
      );
    let mut unknown = Vec::new();
    for (maybe, same) in maybe {
      let pair = (maybe.was.clone(), maybe.key.clone());
      match same {
        Some(true) => {
          verdicts.moved.insert(pair);
        }
        Some(false) => {
          verdicts.not_moved.insert(pair);
        }
        None => unknown.push(maybe.key.clone()),
      }
    }
    for key in unknown {
      self.failed(&key);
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

fn staying_names(record: &Record) -> Vec<String> {
  record
    .staying
    .values()
    .map(|staying| staying.name.clone())
    .collect()
}

pub fn now() -> i64 {
  SystemTime::now()
    .duration_since(UNIX_EPOCH)
    .map_or(0, |since| i64::try_from(since.as_secs()).unwrap_or(0))
}

/// Which folder a mark in Android is for. The path itself could name the
/// user, and each app can read the mark.
pub(super) fn owner_of(path: &str) -> String {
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
