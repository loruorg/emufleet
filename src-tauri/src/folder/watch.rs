//! Says that something changed, on either side. Both watchers wait and cost
//! nothing while nothing happens.

use super::guest::{self, Said};
use super::names;
use super::state::Answer;
use super::tree::Tree;
use super::wire::{GoOn, Running};
use crate::adb::serial::Serial;
use notify::event::{AccessKind, AccessMode, ModifyKind};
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
  /// The record is written, or that did not work.
  Flushed,
}

/// A watch that ends this soon never worked: the image has no `inotifyd`.
const STILLBORN: Duration = Duration::from_secs(2);

/// Watch the folder on the computer. Dropping the result ends it.
pub fn computer(root: &Path, signals: Sender<Signal>) -> notify::Result<RecommendedWatcher> {
  // macOS reports the real path, Windows the one that was asked for.
  let mut roots = vec![root.to_path_buf()];
  roots.extend(root.canonicalize());
  let mut watcher = notify::recommended_watcher(move |event: notify::Result<notify::Event>| {
    // An error is a queue that was too long, or a part that went away.
    if event.is_ok_and(|event| !matters(&roots, &event)) {
      return;
    }
    // The worker is gone when nobody listens.
    let _ = signals.send(Signal::Changed);
  })?;
  watcher.watch(root, RecursiveMode::Recursive)?;
  Ok(watcher)
}

/// Whether an event can be about a file that takes part. In doubt it is.
fn matters(roots: &[PathBuf], event: &notify::Event) -> bool {
  if event.need_rescan() || event.paths.is_empty() {
    return true;
  }
  if matches!(event.kind, EventKind::Access(access) if access != AccessKind::Close(AccessMode::Write))
  {
    return false;
  }
  event.paths.iter().any(|path| {
    let Some(rel) = roots.iter().find_map(|root| path.strip_prefix(root).ok()) else {
      return true;
    };
    if rel.as_os_str().is_empty() {
      // The folder itself. That something in it changed comes with the name of
      // that file too, so only its own removal or rename counts.
      return matches!(
        event.kind,
        EventKind::Remove(_) | EventKind::Modify(ModifyKind::Name(_))
      );
    }
    !rel
      .components()
      .any(|part| names::stays_out(&part.as_os_str().to_string_lossy()))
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

  /// Wait until the system has told all that it has to tell.
  fn calm(seen: &mpsc::Receiver<Signal>) {
    while seen.recv_timeout(Duration::from_millis(700)).is_ok() {}
  }

  #[test]
  fn a_change_on_the_computer_is_seen_and_a_hidden_one_is_not() {
    let root = tempfile::tempdir().expect("root");
    let sub = root.path().join("My photos");
    std::fs::create_dir(&sub).expect("mkdir");
    std::fs::write(sub.join("old.txt"), "x").expect("write");
    let (signals, seen) = mpsc::channel();
    let _watch = computer(root.path(), signals).expect("watch");
    // FSEvents can still report the creation of the folder itself.
    calm(&seen);

    let part = root.path().join(".emufleet-1-1.part");
    std::fs::write(&part, "x").expect("write");
    let hidden = seen.recv_timeout(Duration::from_millis(700));
    assert!(hidden.is_err(), "a hidden file: {hidden:?}");

    type Change<'a> = (&'a str, Box<dyn Fn() -> io::Result<()> + 'a>);
    let changes: Vec<Change> = vec![
      (
        "a new file",
        Box::new(|| std::fs::write(root.path().join("a.txt"), "x")),
      ),
      (
        "a changed file",
        Box::new(|| std::fs::write(root.path().join("a.txt"), "more")),
      ),
      (
        "a part that gets its name",
        Box::new(|| std::fs::rename(&part, root.path().join("whole.txt"))),
      ),
      (
        "a new file in a folder",
        Box::new(|| std::fs::write(sub.join("b.txt"), "x")),
      ),
      (
        "a rename in a folder",
        Box::new(|| std::fs::rename(sub.join("b.txt"), sub.join("c.txt"))),
      ),
      (
        "a removal in a folder",
        Box::new(|| std::fs::remove_file(sub.join("old.txt"))),
      ),
      (
        "a new folder",
        Box::new(|| std::fs::create_dir(root.path().join("new"))),
      ),
    ];
    for (what, change) in changes {
      change().expect(what);
      let told = seen.recv_timeout(Duration::from_secs(10));
      assert_eq!(told, Ok(Signal::Changed), "{what}");
      calm(&seen);
    }
  }

  #[test]
  fn the_folder_itself_counts_only_when_it_goes() {
    use notify::event::{CreateKind, MetadataKind, RemoveKind, RenameMode};
    let roots = [
      PathBuf::from("/var/x/folder"),
      PathBuf::from("/private/var/x/folder"),
    ];
    let event = |kind, path: &str| {
      let event = notify::Event::new(kind).add_path(PathBuf::from(path));
      matters(&roots, &event)
    };
    let touched = EventKind::Modify(ModifyKind::Metadata(MetadataKind::Any));
    for root in ["/var/x/folder", "/private/var/x/folder"] {
      assert!(!event(touched, root));
      assert!(!event(EventKind::Create(CreateKind::Folder), root));
      assert!(event(EventKind::Remove(RemoveKind::Folder), root));
      assert!(event(
        EventKind::Modify(ModifyKind::Name(RenameMode::From)),
        root
      ));
      let file = format!("{root}/sub/a.txt");
      assert!(event(touched, &file));
      assert!(!event(EventKind::Access(AccessKind::Read), &file));
      assert!(event(
        EventKind::Access(AccessKind::Close(AccessMode::Write)),
        &file
      ));
      assert!(!event(touched, &format!("{root}/sub/.hidden/a.txt")));
    }
    assert!(event(touched, "/somewhere/else"), "in doubt it counts");
    let rescan = notify::Event::new(EventKind::Other).set_flag(notify::event::Flag::Rescan);
    assert!(matters(&roots, &rescan));
  }
}
