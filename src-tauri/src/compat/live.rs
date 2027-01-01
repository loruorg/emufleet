//! Which apps are starting, running or closing now. In memory only.
//!
//! Each start has a number. An event of an earlier start finds another
//! number, or none, and changes nothing. So an app that is gone can never
//! come back as running.

use super::files::Build;
use super::model::{AppState, Failure, Options};
use crate::phones::model::Route;
use crate::phones::values::Object;
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Duration;
use tokio::sync::{oneshot, watch};

/// Tells whoever opened the app how the start went.
pub type Told = oneshot::Sender<Result<(), Failure>>;

#[derive(Debug)]
struct Live {
  attempt: u64,
  phase: Phase,
  /// The number of its session, when BareAPK has given one.
  session: Option<String>,
  runs_with: RunsWith,
}

/// What an app was started with.
#[derive(Debug, Clone, PartialEq)]
pub struct RunsWith {
  pub options: Options,
  pub build: Build,
  pub route: Route,
  /// What the app reads from its phone.
  pub device: Object,
}

#[derive(Debug)]
enum Phase {
  Starting(Told),
  Running,
  Closing,
  /// It is gone, and what happened is being saved.
  Ending,
}

/// What a request to open an app has to do.
#[derive(Debug)]
pub enum Opening {
  /// Start it, and tell how it went.
  Start {
    attempt: u64,
    outcome: oneshot::Receiver<Result<(), Failure>>,
  },
  /// It runs: bring its window to the front.
  Front(String),
  /// A start is under way.
  Under,
  /// It is still closing.
  Closing,
}

/// What a request to close an app has to do.
#[derive(Debug, PartialEq, Eq)]
pub enum Closing {
  /// It does not run.
  Nothing,
  Stop {
    attempt: u64,
    /// `None` while BareAPK has not answered the start.
    session: Option<String>,
  },
}

/// What an app did when it ended.
#[derive(Debug)]
pub enum End {
  /// It started, and somebody waits to hear how that went.
  AtStart(Told),
  ByItself,
  /// A person had closed it.
  Closed,
}

#[derive(Debug)]
pub struct Table {
  apps: Mutex<HashMap<String, Live>>,
  /// Counts the ends, for those who wait for one.
  ends: watch::Sender<u64>,
  attempts: AtomicU64,
}

impl Default for Table {
  fn default() -> Self {
    Self {
      apps: Mutex::default(),
      ends: watch::channel(0).0,
      attempts: AtomicU64::new(1),
    }
  }
}

impl Table {
  fn apps(&self) -> MutexGuard<'_, HashMap<String, Live>> {
    self.apps.lock().unwrap_or_else(PoisonError::into_inner)
  }

  pub fn state(&self, id: &str) -> AppState {
    match self.apps().get(id).map(|live| &live.phase) {
      None => AppState::Stopped,
      Some(Phase::Starting(_)) => AppState::Starting,
      Some(Phase::Running) => AppState::Running,
      Some(Phase::Closing | Phase::Ending) => AppState::Closing,
    }
  }

  /// What an app was started with, and what it has changed since.
  pub fn runs_with(&self, id: &str) -> Option<RunsWith> {
    self.apps().get(id).map(|live| live.runs_with.clone())
  }

  /// A start uses this instead.
  pub fn starts_with(&self, id: &str, attempt: u64, runs_with: RunsWith) {
    let mut apps = self.apps();
    if let Some(live) = apps.get_mut(id).filter(|live| live.attempt == attempt) {
      live.runs_with = runs_with;
    }
  }

  /// The number of the start and the session of a running app.
  pub fn session(&self, id: &str) -> Option<(u64, String)> {
    let apps = self.apps();
    let live = apps.get(id)?;
    let session = live.session.clone()?;
    matches!(live.phase, Phase::Running).then_some((live.attempt, session))
  }

  /// The same of an app that runs or is about to: it has the values of its
  /// phone already.
  pub fn any_session(&self, id: &str) -> Option<(u64, String)> {
    let apps = self.apps();
    let live = apps.get(id)?;
    let session = live.session.clone()?;
    let is_there = matches!(live.phase, Phase::Starting(_) | Phase::Running);
    is_there.then_some((live.attempt, session))
  }

  /// Apps that did not end yet.
  pub fn count(&self) -> usize {
    self.apps().len()
  }

  pub fn open(&self, id: &str, runs_with: RunsWith) -> Opening {
    let mut apps = self.apps();
    if let Some(live) = apps.get(id) {
      return match (&live.phase, &live.session) {
        (Phase::Running, Some(session)) => Opening::Front(session.clone()),
        (Phase::Closing | Phase::Ending, _) => Opening::Closing,
        _ => Opening::Under,
      };
    }
    let attempt = self.attempts.fetch_add(1, Ordering::Relaxed);
    let (told, outcome) = oneshot::channel();
    apps.insert(
      id.to_string(),
      Live {
        attempt,
        phase: Phase::Starting(told),
        session: None,
        runs_with,
      },
    );
    Opening::Start { attempt, outcome }
  }

  /// BareAPK has a session for this start. False when nobody wants it any
  /// more, so it has to end.
  pub fn has_session(&self, id: &str, attempt: u64, session: &str) -> bool {
    let mut apps = self.apps();
    let Some(live) = apps.get_mut(id).filter(|live| live.attempt == attempt) else {
      return false;
    };
    live.session = Some(session.to_string());
    matches!(live.phase, Phase::Starting(_))
  }

  /// The app is on the screen. Answers whom to tell, when that is news.
  pub fn shown(&self, id: &str, attempt: u64) -> Option<Told> {
    let mut apps = self.apps();
    let live = apps.get_mut(id).filter(|live| live.attempt == attempt)?;
    if !matches!(live.phase, Phase::Starting(_)) {
      return None;
    }
    match std::mem::replace(&mut live.phase, Phase::Running) {
      Phase::Starting(told) => Some(told),
      Phase::Running | Phase::Closing | Phase::Ending => None,
    }
  }

  pub fn close(&self, id: &str) -> Closing {
    let mut apps = self.apps();
    let Some(live) = apps.get_mut(id) else {
      return Closing::Nothing;
    };
    if !matches!(live.phase, Phase::Ending)
      && let Phase::Starting(told) = std::mem::replace(&mut live.phase, Phase::Closing)
    {
      let _ = told.send(Err(Failure::cancelled(
        "The app was closed while it started.",
      )));
    }
    Closing::Stop {
      attempt: live.attempt,
      session: live.session.clone(),
    }
  }

  /// The app is gone. It counts as closing until [`Table::over`], so nobody
  /// sees it stopped without the reason. `None` when this start has ended
  /// already.
  pub fn ended(&self, id: &str, attempt: u64) -> Option<End> {
    let mut apps = self.apps();
    let live = apps.get_mut(id).filter(|live| live.attempt == attempt)?;
    match std::mem::replace(&mut live.phase, Phase::Ending) {
      Phase::Starting(told) => Some(End::AtStart(told)),
      Phase::Running => Some(End::ByItself),
      Phase::Closing => Some(End::Closed),
      Phase::Ending => None,
    }
  }

  /// What happened is saved: the app is stopped now.
  pub fn over(&self, id: &str, attempt: u64) {
    {
      let mut apps = self.apps();
      if apps.get(id).is_none_or(|live| live.attempt != attempt) {
        return;
      }
      apps.remove(id);
    }
    self.ends.send_modify(|count| *count += 1);
  }

  /// A running app got something new without a new start.
  pub fn applied(&self, id: &str, change: impl FnOnce(&mut RunsWith)) {
    if let Some(live) = self.apps().get_mut(id) {
      change(&mut live.runs_with);
    }
  }

  /// Wait until the app is gone. False when it takes longer than `limit`.
  pub async fn gone(&self, id: &str, limit: Duration) -> bool {
    let mut ends = self.ends.subscribe();
    let wait = async {
      while self.state(id) != AppState::Stopped {
        if ends.changed().await.is_err() {
          return;
        }
      }
    };
    tokio::time::timeout(limit, wait).await.is_ok()
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::compat::model::FailureKind;

  fn plain() -> RunsWith {
    RunsWith {
      options: Options::default(),
      build: Build {
        version_code: 1,
        number: 0,
      },
      route: Route::Computer,
      device: Object::new(),
    }
  }

  type Outcome = oneshot::Receiver<Result<(), Failure>>;

  fn start(table: &Table) -> (u64, Outcome) {
    match table.open("x", plain()) {
      Opening::Start { attempt, outcome } => (attempt, outcome),
      other => panic!("not a start: {other:?}"),
    }
  }

  #[test]
  fn a_start_becomes_a_run_and_ends() {
    let table = Table::default();
    let (attempt, _outcome) = start(&table);
    assert_eq!(table.state("x"), AppState::Starting);
    assert!(matches!(table.open("x", plain()), Opening::Under));
    assert!(table.has_session("x", attempt, "1"));
    assert_eq!(table.session("x"), None);
    assert!(table.shown("x", attempt).is_some());
    assert!(table.shown("x", attempt).is_none());
    assert_eq!(table.session("x"), Some((attempt, "1".to_string())));
    assert!(matches!(table.open("x", plain()), Opening::Front(s) if s == "1"));
    assert!(matches!(table.ended("x", attempt), Some(End::ByItself)));
    assert!(table.ended("x", attempt).is_none());
    // Its failure is not saved yet, so it does not count as stopped.
    assert_eq!(table.state("x"), AppState::Closing);
    assert!(matches!(table.open("x", plain()), Opening::Closing));
    table.over("x", attempt);
    assert_eq!(table.state("x"), AppState::Stopped);
  }

  #[test]
  fn news_of_an_earlier_start_changes_nothing() {
    let table = Table::default();
    let (first, _outcome) = start(&table);
    assert!(matches!(table.ended("x", first), Some(End::AtStart(_))));
    table.over("x", first);
    let (second, _outcome) = start(&table);
    assert!(table.shown("x", first).is_none());
    assert!(!table.has_session("x", first, "1"));
    assert!(table.ended("x", first).is_none());
    table.over("x", first);
    assert_eq!(table.state("x"), AppState::Starting);
    assert!(table.shown("x", second).is_some());
    assert!(table.ended("x", second).is_some());
    table.over("x", second);
    // The last picture of an app that is gone.
    assert!(table.shown("x", second).is_none());
    assert_eq!(table.state("x"), AppState::Stopped);
  }

  #[test]
  fn a_close_during_the_start_cancels_it() {
    let table = Table::default();
    let (attempt, mut outcome) = start(&table);
    let stop = Closing::Stop {
      attempt,
      session: None,
    };
    assert_eq!(table.close("x"), stop);
    let told = outcome.try_recv().expect("told").expect_err("cancelled");
    assert_eq!(told.kind, FailureKind::Cancelled);
    assert!(!table.has_session("x", attempt, "1"));
    assert!(table.shown("x", attempt).is_none());
    assert!(matches!(table.ended("x", attempt), Some(End::Closed)));
    table.over("x", attempt);
    assert_eq!(table.close("x"), Closing::Nothing);
  }

  #[tokio::test]
  async fn a_wait_ends_with_the_app() {
    let table = std::sync::Arc::new(Table::default());
    let (attempt, _outcome) = start(&table);
    assert!(!table.gone("x", Duration::from_millis(20)).await);
    let waiting = {
      let table = table.clone();
      tokio::spawn(async move { table.gone("x", Duration::from_secs(5)).await })
    };
    tokio::task::yield_now().await;
    table.over("x", attempt);
    assert!(waiting.await.expect("join"));
    assert!(table.gone("y", Duration::ZERO).await);
  }
}
