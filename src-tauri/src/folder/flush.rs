//! Writes the common state down, beside the work.
//!
//! The record on the disk may lag behind the folder: what is missing in it is
//! compared and found the same. It must never run ahead. A file that it calls
//! known, and that a power cut or a killed emulator then empties or takes away,
//! would look like a change or a deletion by the user. So first all that is
//! known goes to the disks of both sides, then Android gets a new mark, and
//! then the record with that mark is written. When this is cut off anywhere,
//! the marks differ, and nothing is deleted or replaced at the next start.
//!
//! A busy disk can take many seconds for this. The folder goes on meanwhile.

use super::guest;
use super::host;
use super::link::Link;
use super::record::Record;
use super::watch::Signal;
use crate::adb::serial::Serial;
use std::cell::Cell;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// How long the mark may still take when the folder is asked to rest. A loaded
/// snapshot does not know the command any more, so its answer never comes.
const LAST_WORD: Duration = Duration::from_secs(2);

/// Keys and paths on the computer of files that are known since the last flush.
pub type Fresh = Vec<(String, PathBuf)>;

pub struct Flush {
  mark: String,
  /// Locked while it writes the mark and the record.
  stage: Arc<Mutex<Stage>>,
  /// It has a connection to the emulator.
  talks: Arc<AtomicBool>,
  fresh: Fresh,
  thread: JoinHandle<io::Result<Fresh>>,
}

#[derive(Default)]
struct Stage {
  /// It must write no mark and no record any more.
  ended: bool,
  /// Android has its mark.
  marked: bool,
}

/// What is left of a flush that was ended.
pub struct Ended {
  /// The mark that it gave to Android.
  pub mark: Option<String>,
  /// All files that it was for.
  pub fresh: Fresh,
}

pub struct Job {
  pub link: Link,
  pub serial: Serial,
  /// The state to write down, as it is now.
  pub record: Record,
  pub file: PathBuf,
  /// What the mark says about the folder that it is for.
  pub owner: String,
  pub fresh: Fresh,
  /// The mark that Android has.
  pub from: String,
  /// Told when it is done.
  pub done: Sender<Signal>,
}

impl Flush {
  pub fn start(job: Job) -> io::Result<Self> {
    let mark = uuid::Uuid::new_v4().simple().to_string();
    let stage = Arc::new(Mutex::new(Stage::default()));
    let talks = Arc::new(AtomicBool::new(false));
    let fresh = job.fresh.clone();
    let thread = std::thread::Builder::new()
      .name("folder-flush".into())
      .spawn({
        let (mark, stage, talks) = (mark.clone(), Arc::clone(&stage), Arc::clone(&talks));
        move || {
          let done = job.done.clone();
          let result = write_down(job, &mark, &stage, &talks);
          talks.store(false, Ordering::SeqCst);
          // The worker is gone when nobody listens.
          let _ = done.send(Signal::Flushed);
          result
        }
      })?;
    Ok(Self {
      mark,
      stage,
      talks,
      fresh,
      thread,
    })
  }

  /// The mark that Android gets, or has already.
  pub fn mark(&self) -> &str {
    &self.mark
  }

  pub fn is_done(&self) -> bool {
    self.thread.is_finished()
  }

  /// What a flush that is done says: the files that did not get to the disk of
  /// the computer, so that the next one tries them again.
  pub fn finish(self) -> io::Result<Fresh> {
    self
      .thread
      .join()
      .unwrap_or_else(|_| Err(io::Error::other("the flush ended with a panic")))
  }

  /// End it. From now on it writes no mark and no record, but the disks can be
  /// busy with it for longer.
  pub fn cancel(self) -> Ended {
    let mut stage = lock(&self.stage);
    stage.ended = true;
    let marked = stage.marked;
    drop(stage);
    Ended {
      mark: marked.then_some(self.mark),
      fresh: self.fresh,
    }
  }

  /// End it, and wait until its connection is closed.
  pub fn hang_up(self) {
    lock(&self.stage).ended = true;
    while self.talks.load(Ordering::SeqCst) {
      std::thread::sleep(Duration::from_millis(20));
    }
  }
}

fn lock(stage: &Mutex<Stage>) -> MutexGuard<'_, Stage> {
  stage.lock().unwrap_or_else(PoisonError::into_inner)
}

fn write_down(
  mut job: Job,
  mark: &str,
  stage: &Mutex<Stage>,
  talks: &AtomicBool,
) -> io::Result<Fresh> {
  let go_on = || {
    if lock(stage).ended {
      return Err(io::Error::other("ended"));
    }
    job.link.go_on()
  };
  let paths: Vec<PathBuf> = job.fresh.iter().map(|(_, path)| path.clone()).collect();
  let durable = host::make_durable(&paths);
  let left = keep_durable(&mut job.record, job.fresh, &durable);

  // Before the look at the stage: who hangs up sees one of the two.
  talks.store(true, Ordering::SeqCst);
  go_on()?;
  if !guest::settle(&job.serial, &go_on)? {
    return Err(io::Error::other("Android did not write to its disk"));
  }
  {
    // The mark and the record belong together, so nobody ends it in between.
    let mut stage = lock(stage);
    if stage.ended {
      return Err(io::Error::other("ended"));
    }
    let asked = Cell::new(None);
    let finish = || {
      job.link.go_on().or_else(|why| {
        let since = asked.get().unwrap_or_else(Instant::now);
        asked.set(Some(since));
        if since.elapsed() < LAST_WORD {
          Ok(())
        } else {
          Err(why)
        }
      })
    };
    if !guest::replace_mark(&job.serial, &job.from, mark, &job.owner, &finish)? {
      return Err(io::Error::other("Android did not take the mark"));
    }
    stage.marked = true;
    job.record.mark = mark.to_string();
    save(&job.record, &job.file)?;
  }
  // Without this, the mark is lost when the emulator is stopped soon. That
  // only costs the trust, so it does not matter how it ends.
  let _ = guest::settle(&job.serial, &go_on);
  Ok(left)
}

fn save(record: &Record, file: &Path) -> io::Result<()> {
  record.save(file).map_err(io::Error::other)
}

/// Take files out of the record that are not on the disk. Returns them.
fn keep_durable(record: &mut Record, fresh: Fresh, durable: &[bool]) -> Fresh {
  let mut left = Vec::new();
  for ((key, path), durable) in fresh.into_iter().zip(durable) {
    if !durable {
      record.files.remove(&key);
      left.push((key, path));
    }
  }
  left
}

#[cfg(test)]
mod tests {
  use super::super::record::{Common, Stat};
  use super::*;

  #[test]
  fn what_is_not_on_the_disk_is_not_in_the_record() {
    let mut record = Record::default();
    let stat = Stat { size: 1, time: 1 };
    let mut fresh = Vec::new();
    for key in ["a", "b"] {
      record.keep(
        key,
        Common {
          computer: stat,
          android: stat,
          again: false,
        },
      );
      fresh.push((key.to_string(), PathBuf::from(key)));
    }
    let left = keep_durable(&mut record, fresh, &[true, false]);
    assert_eq!(record.files.keys().collect::<Vec<_>>(), ["a"]);
    assert_eq!(left, [("b".to_string(), PathBuf::from("b"))]);
  }
}
