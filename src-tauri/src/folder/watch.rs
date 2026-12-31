//! Says that something changed, on either side. Both watchers wait and cost
//! nothing while nothing happens.

use super::guest::{self, Said};
use super::names;
use super::state::Answer;
use super::tree::Tree;
use super::wire::{GoOn, Running};
use crate::adb::serial::Serial;
use notify::event::{AccessKind, AccessMode};
use notify::{EventKind, RecommendedWatcher, RecursiveMode, Watcher};
use std::io::{self, BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::time::{Duration, Instant};

/// Something for the worker of a folder to look at.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Signal {
  Changed,
  /// The watch in Android ended by itself. `true` when it never worked. One
  /// that was stopped for a new one says nothing.
  Ended(bool),
  /// The setting changed.
  Wake,
  /// What the user said to the question of the folder.
  Answer(Answer),
}

/// A watch that ends this soon never worked: the image has no `inotifyd`.
const STILLBORN: Duration = Duration::from_secs(2);

/// Watch the folder on the computer. Dropping the result ends it.
pub fn computer(root: &Path, signals: Sender<Signal>) -> notify::Result<RecommendedWatcher> {
  let base = root.canonicalize().unwrap_or_else(|_| root.to_path_buf());
  let mut watcher = notify::recommended_watcher(move |event: notify::Result<notify::Event>| {
    let matters = match event {
      Ok(event) => is_change(event.kind) && takes_part(&base, &event.paths),
      // The queue was too long, or a part went away: look at everything.
      Err(_) => true,
    };
    if matters {
      // The worker is gone when nobody listens.
      let _ = signals.send(Signal::Changed);
    }
  })?;
  watcher.watch(root, RecursiveMode::Recursive)?;
  Ok(watcher)
}

fn is_change(kind: EventKind) -> bool {
  match kind {
    EventKind::Access(access) => access == AccessKind::Close(AccessMode::Write),
    _ => true,
  }
}

fn takes_part(base: &Path, paths: &[PathBuf]) -> bool {
  paths.is_empty()
    || paths.iter().any(|path| {
      path.strip_prefix(base).map_or(true, |rel| {
        !rel
          .components()
          .any(|part| names::stays_out(&part.as_os_str().to_string_lossy()))
      })
    })
}

/// The watch in Android, and the folders that it covers.
pub struct Android {
  running: Running,
  stopped: Arc<AtomicBool>,
  covers: Vec<String>,
}

impl Android {
  /// `None` when there are too many folders to watch.
  pub fn start(
    serial: &Serial,
    tree: &Tree,
    signals: Sender<Signal>,
    go_on: GoOn,
  ) -> io::Result<Option<Self>> {
    let Some(command) = guest::watch_command(tree) else {
      return Ok(None);
    };
    let running = Running::start(serial, &command, go_on)?;
    let output = running.output()?;
    let mut input = running.output()?;
    let since = Instant::now();
    let stopped = Arc::new(AtomicBool::new(false));
    let stop = Arc::clone(&stopped);
    std::thread::Builder::new()
      .name("folder-watch".into())
      .spawn(move || {
        let mut lines = BufReader::new(output).split(b'\n');
        let mut ready = false;
        while let Some(Ok(line)) = lines.next() {
          let matters = match guest::read_watch(&String::from_utf8_lossy(&line)) {
            Said::Change => true,
            // What changed before this moment needs one more look.
            Said::Ready if !ready => {
              ready = true;
              // A lost connection ends the loop, too.
              let _ = input.write_all(b"\n");
              true
            }
            Said::Ready | Said::Nothing => false,
          };
          if matters && signals.send(Signal::Changed).is_err() {
            return;
          }
        }
        if !stop.load(Ordering::SeqCst) {
          // The worker is gone when nobody listens.
          let _ = signals.send(Signal::Ended(since.elapsed() < STILLBORN));
        }
      })?;
    Ok(Some(Self {
      running,
      stopped,
      covers: tree.dirs.keys().cloned().collect(),
    }))
  }

  pub fn covers(&self, tree: &Tree) -> bool {
    self.covers.iter().eq(tree.dirs.keys())
  }
}

impl Drop for Android {
  fn drop(&mut self) {
    self.stopped.store(true, Ordering::SeqCst);
    self.running.stop();
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use std::sync::mpsc;

  #[test]
  fn a_change_on_the_computer_is_seen_and_a_hidden_one_is_not() {
    let root = tempfile::tempdir().expect("root");
    let (signals, seen) = mpsc::channel();
    let _watch = computer(root.path(), signals).expect("watch");
    // FSEvents can still report the creation of the folder itself.
    while seen.recv_timeout(Duration::from_millis(700)).is_ok() {}
    std::fs::write(root.path().join(".emufleet-1-1.part"), "x").expect("write");
    let hidden = seen.recv_timeout(Duration::from_millis(500));
    assert!(hidden.is_err(), "{hidden:?}");
    std::fs::write(root.path().join("a.txt"), "x").expect("write");
    assert_eq!(
      seen.recv_timeout(Duration::from_secs(5)),
      Ok(Signal::Changed)
    );
  }

  #[test]
  fn reading_a_file_is_no_change() {
    assert!(!is_change(EventKind::Access(AccessKind::Read)));
    assert!(is_change(EventKind::Access(AccessKind::Close(
      AccessMode::Write
    ))));
    assert!(is_change(EventKind::Remove(
      notify::event::RemoveKind::File
    )));
  }
}
