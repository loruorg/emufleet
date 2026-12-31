//! The one `bareapk driver` process, and the JSON lines between it and us.
//!
//! A request has a number, and its answer has the same one. Events of an app
//! carry the number of its session, and progress of a request the number of
//! the request. A thread reads the answers, so any number of requests can
//! wait at the same time.
//!
//! When the process ends, every request that waits fails and every stream of
//! events ends, so nothing waits for a program that is gone. What the methods
//! mean is in [`super::calls`].

use crate::runtime::proc::{kill_and_reap, user_command};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::Path;
use std::process::{Child, ChildStdin, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::Duration;
use tokio::sync::{mpsc, oneshot};

/// How much of the error output is kept for a report.
const ERROR_TAIL_BYTES: usize = 8 * 1024;
/// How long the process may take to exit after its output has closed.
const LAST_BREATH: Duration = Duration::from_secs(2);

pub type Events = mpsc::UnboundedReceiver<Value>;

/// Why a request has no result.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CallError {
  /// The program answered with an error.
  Refused(Refusal),
  /// The program is gone. Its last words, if any.
  Gone(String),
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Refusal {
  pub kind: String,
  pub message: String,
  #[serde(default)]
  pub abi: Option<String>,
}

type Answer = Result<Value, CallError>;

#[derive(Debug)]
pub struct Driver {
  input: Mutex<Option<ChildStdin>>,
  shared: Arc<Shared>,
  next: AtomicU64,
}

#[derive(Debug)]
struct Shared {
  child: Mutex<Child>,
  state: Mutex<State>,
  ended: Condvar,
}

#[derive(Debug, Default)]
struct State {
  gone: bool,
  waiting: HashMap<u64, Waiting>,
  sessions: HashMap<String, Session>,
  errors: Vec<u8>,
}

#[derive(Debug)]
struct Waiting {
  answer: oneshot::Sender<Answer>,
  progress: Option<mpsc::UnboundedSender<Value>>,
}

/// The events of one session. They can come before the answer that names the
/// session, so the receiver waits here until somebody takes it.
#[derive(Debug)]
struct Session {
  sender: mpsc::UnboundedSender<Value>,
  receiver: Option<Events>,
}

impl Default for Session {
  fn default() -> Self {
    let (sender, receiver) = mpsc::unbounded_channel();
    Self {
      sender,
      receiver: Some(receiver),
    }
  }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
  mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// One line from the program.
#[derive(Debug, Deserialize)]
struct Line {
  #[serde(default)]
  id: Option<u64>,
  #[serde(default)]
  result: Value,
  #[serde(default)]
  error: Option<Refusal>,
  #[serde(default)]
  app: Option<String>,
  #[serde(default)]
  request: Option<u64>,
  #[serde(default)]
  event: Option<Value>,
}

impl Driver {
  pub fn start(program: &Path, data: &Path, arguments: &[String]) -> std::io::Result<Arc<Self>> {
    let mut child = user_command(program)
      .args(arguments)
      .arg("--data")
      .arg(data)
      .arg("driver")
      .stdin(Stdio::piped())
      .stdout(Stdio::piped())
      .stderr(Stdio::piped())
      .spawn()?;
    log::info!("started {} as {}", program.display(), child.id());
    let (input, output, errors) = (child.stdin.take(), child.stdout.take(), child.stderr.take());
    let shared = Arc::new(Shared {
      child: Mutex::new(child),
      state: Mutex::default(),
      ended: Condvar::new(),
    });
    if let Some(errors) = errors {
      let shared = shared.clone();
      std::thread::spawn(move || shared.keep_errors(errors));
    }
    {
      let shared = shared.clone();
      std::thread::spawn(move || {
        if let Some(output) = output {
          shared.read(BufReader::new(output));
        }
        shared.finish();
      });
    }
    Ok(Arc::new(Self {
      input: Mutex::new(input),
      shared,
      next: AtomicU64::new(1),
    }))
  }

  /// The end of its error output.
  pub fn last_words(&self) -> String {
    let state = lock(&self.shared.state);
    String::from_utf8_lossy(&state.errors).trim().to_string()
  }

  pub fn is_alive(&self) -> bool {
    !lock(&self.shared.state).gone
  }

  /// Ask for something and wait for the answer. `progress` gets the events
  /// of this request.
  pub async fn call(
    &self,
    method: &str,
    params: Value,
    progress: Option<mpsc::UnboundedSender<Value>>,
  ) -> Answer {
    let id = self.next.fetch_add(1, Ordering::Relaxed);
    let (answer, answered) = oneshot::channel();
    {
      let mut state = lock(&self.shared.state);
      if state.gone {
        return Err(state.gone_error());
      }
      state.waiting.insert(id, Waiting { answer, progress });
    }
    let line = json!({ "id": id, "method": method, "params": params });
    let written = match lock(&self.input).as_mut() {
      Some(input) => writeln!(input, "{line}")
        .and_then(|()| input.flush())
        .is_ok(),
      None => false,
    };
    if !written {
      let mut state = lock(&self.shared.state);
      state.waiting.remove(&id);
      return Err(state.gone_error());
    }
    match answered.await {
      Ok(answer) => answer,
      Err(_) => Err(lock(&self.shared.state).gone_error()),
    }
  }

  /// The events of a session, from its first one. Only the first caller gets
  /// them.
  pub fn events(&self, session: &str) -> Events {
    let mut state = lock(&self.shared.state);
    if state.gone {
      return mpsc::unbounded_channel().1;
    }
    let known = state.sessions.entry(session.to_string()).or_default();
    known
      .receiver
      .take()
      .unwrap_or_else(|| mpsc::unbounded_channel().1)
  }

  /// Close the input. The program then ends all apps at the same time, gives
  /// each one the time to save, and exits. After `wait` it is killed.
  /// True when it went by itself.
  pub fn finish(&self, wait: Duration) -> bool {
    lock(&self.input).take();
    let state = lock(&self.shared.state);
    let (state, _) = self
      .shared
      .ended
      .wait_timeout_while(state, wait, |state| !state.gone)
      .unwrap_or_else(PoisonError::into_inner);
    let gone = state.gone;
    drop(state);
    if !gone {
      // The thread that reads takes its exit code. A process that waits for a
      // stalled disk takes long to go, and a quit does not wait for that.
      let _ = lock(&self.shared.child).kill();
    }
    gone
  }

  #[cfg(test)]
  pub fn kill(&self) {
    let _ = lock(&self.shared.child).kill();
  }
}

impl Drop for Driver {
  fn drop(&mut self) {
    // The program ends when its input closes. The reader thread takes its
    // exit code.
    lock(&self.input).take();
  }
}

impl State {
  fn gone_error(&self) -> CallError {
    CallError::Gone(String::from_utf8_lossy(&self.errors).trim().to_string())
  }
}

impl Shared {
  fn read(&self, output: impl BufRead) {
    for line in output.lines() {
      let Ok(line) = line else { return };
      match serde_json::from_str::<Line>(&line) {
        Ok(line) => self.deliver(line),
        Err(error) => log::warn!("a line from bareapk cannot be read: {error}"),
      }
    }
  }

  fn deliver(&self, line: Line) {
    let mut state = lock(&self.state);
    if let Some(event) = line.event {
      if let Some(app) = line.app {
        let is_last = event.get("event").and_then(Value::as_str) == Some("ended");
        let session = state.sessions.entry(app.clone()).or_default();
        let _ = session.sender.send(event);
        // Nobody takes the events of a session that is over and known.
        if is_last && session.receiver.is_none() {
          state.sessions.remove(&app);
        }
      } else if let Some(progress) = line
        .request
        .and_then(|request| state.waiting.get(&request))
        .and_then(|waiting| waiting.progress.as_ref())
      {
        let _ = progress.send(event);
      }
      return;
    }
    let Some(waiting) = line.id.and_then(|id| state.waiting.remove(&id)) else {
      if let Some(error) = line.error {
        log::warn!("bareapk refused a line: {}", error.message);
      }
      return;
    };
    let answer = match line.error {
      Some(refusal) => Err(CallError::Refused(refusal)),
      None => Ok(line.result),
    };
    let _ = waiting.answer.send(answer);
  }

  fn keep_errors(&self, mut errors: impl Read) {
    let mut part = [0; 4096];
    while let Ok(count @ 1..) = errors.read(&mut part) {
      let tail = &mut lock(&self.state).errors;
      tail.extend_from_slice(&part[..count]);
      let extra = tail.len().saturating_sub(ERROR_TAIL_BYTES);
      tail.drain(..extra);
    }
  }

  /// The output has closed: the process is gone, or will be at once.
  fn finish(&self) {
    let deadline = std::time::Instant::now() + LAST_BREATH;
    loop {
      match lock(&self.child).try_wait() {
        Ok(None) if std::time::Instant::now() < deadline => {}
        Ok(Some(status)) => {
          log::info!("bareapk has ended: {status}");
          break;
        }
        _ => {
          kill_and_reap(&mut lock(&self.child));
          break;
        }
      }
      std::thread::sleep(Duration::from_millis(20));
    }
    let mut state = lock(&self.state);
    state.gone = true;
    // Dropped, so everybody who waits hears about it.
    state.waiting.clear();
    state.sessions.clear();
    drop(state);
    self.ended.notify_all();
  }
}
