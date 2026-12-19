//! Recording: every input that reaches a device, with its time.
//!
//! The hook is in [`crate::stream::input::Injector`], which every gesture,
//! key and text passes through on its way to a device: the screen, keymaps,
//! sync group followers, the API and macro playback. So a recording holds
//! what the device got, not what one window sent.
//!
//! Points are kept as fractions of the screen the device had at that time.
//! When the recording stops, the events become steps: one finger that goes
//! down and up in place becomes a tap or a long press, one that moves in a
//! straight line becomes a swipe, and anything else stays as raw touch steps
//! with their times.

use super::model::{Action, MAX_HOLD_MS, MAX_SWIPE_MS, MAX_TEXT_CHARS, Step, TouchPhase};
use crate::stream::input::PointerPhase;
use serde::Serialize;
use std::collections::{BTreeSet, HashMap};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::Instant;

/// The most events one recording keeps. More are dropped and the recording
/// says so.
pub const MAX_EVENTS: usize = 20_000;
/// A finger that moves less than this share of the screen did not move.
pub const TAP_SLOP: f64 = 0.02;
/// A finger held this long or longer is a long press.
pub const LONG_PRESS_MS: u64 = 500;
/// A path that leaves its straight line by less than this is a swipe.
pub const LINE_SLOP: f64 = 0.03;

/// One input as the device got it. Points are fractions of the screen.
#[derive(Debug, Clone, PartialEq)]
pub enum Input {
  Tap {
    at: (f64, f64),
    hold_ms: u64,
  },
  Swipe {
    from: (f64, f64),
    to: (f64, f64),
    duration_ms: u64,
  },
  Scroll {
    from: (f64, f64),
    to: (f64, f64),
  },
  Pointer {
    phase: PointerPhase,
    at: (f64, f64),
    finger: u32,
  },
  Key {
    key: String,
    long_press: bool,
    times: u32,
  },
  Text {
    text: String,
  },
}

/// A recording in progress, as the UI shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Recording {
  pub device_id: String,
  /// RFC 3339.
  pub started_at: String,
  pub events: usize,
  /// True when events were dropped at [`MAX_EVENTS`].
  pub full: bool,
}

struct Session {
  started: Instant,
  started_at: String,
  events: Vec<(u64, Input)>,
  full: bool,
}

/// Every recording in progress, by device.
#[derive(Default)]
pub struct Recorder {
  /// The number of sessions, read without the lock on every input.
  active: AtomicUsize,
  sessions: Mutex<HashMap<String, Session>>,
}

impl Recorder {
  /// Start recording a device. Refused when it already records.
  pub fn start(&self, device_id: &str, started_at: String) -> Result<Recording, String> {
    let mut sessions = self.lock();
    if sessions.contains_key(device_id) {
      return Err("This device is already recording.".to_string());
    }
    sessions.insert(
      device_id.to_string(),
      Session {
        started: Instant::now(),
        started_at,
        events: Vec::new(),
        full: false,
      },
    );
    self.active.store(sessions.len(), Ordering::Release);
    Ok(info(device_id, &sessions[device_id]))
  }

  /// Stop recording a device and give back its steps.
  pub fn stop(&self, device_id: &str) -> Result<Vec<Step>, String> {
    let mut sessions = self.lock();
    let session = sessions
      .remove(device_id)
      .ok_or_else(|| "This device is not recording.".to_string())?;
    self.active.store(sessions.len(), Ordering::Release);
    Ok(to_steps(&session.events))
  }

  /// Keep an input when its device records. `input` is built only then.
  pub fn note(&self, device_id: &str, input: impl FnOnce() -> Input) {
    if self.active.load(Ordering::Acquire) == 0 {
      return;
    }
    let mut sessions = self.lock();
    let Some(session) = sessions.get_mut(device_id) else {
      return;
    };
    if session.events.len() >= MAX_EVENTS {
      session.full = true;
      return;
    }
    let at = session.started.elapsed().as_millis() as u64;
    session.events.push((at, input()));
  }

  pub fn list(&self) -> Vec<Recording> {
    let sessions = self.lock();
    let mut all: Vec<Recording> = sessions.iter().map(|(id, s)| info(id, s)).collect();
    all.sort_by(|a, b| a.device_id.cmp(&b.device_id));
    all
  }

  fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<String, Session>> {
    self.sessions.lock().unwrap_or_else(|e| e.into_inner())
  }
}

fn info(device_id: &str, session: &Session) -> Recording {
  Recording {
    device_id: device_id.to_string(),
    started_at: session.started_at.clone(),
    events: session.events.len(),
    full: session.full,
  }
}

/// The process-wide recorder.
pub fn recorder() -> &'static Recorder {
  static RECORDER: OnceLock<Recorder> = OnceLock::new();
  RECORDER.get_or_init(Recorder::default)
}

/// Keep an input for a recording of `device_id`. Costs one atomic load when
/// nothing records.
pub fn note(device_id: &str, input: impl FnOnce() -> Input) {
  recorder().note(device_id, input);
}

/// Recorded events, in time order, as steps.
///
/// Each step's delay is the time from the end of the step before it to its
/// own start, so the steps start at the times they were recorded.
pub fn to_steps(events: &[(u64, Input)]) -> Vec<Step> {
  let mut timed: Vec<(u64, Action)> = Vec::new();
  let mut down: BTreeSet<u32> = BTreeSet::new();
  let mut index = 0;
  while index < events.len() {
    let (at, input) = &events[index];
    if let Input::Pointer {
      phase: PointerPhase::Down,
      finger,
      ..
    } = input
      && down.is_empty()
      && let Some((action, end)) = gesture(events, index, *finger)
    {
      timed.push((*at, action));
      index = end + 1;
      continue;
    }
    timed.push((*at, action_of(input, &mut down)));
    index += 1;
  }

  let mut steps = Vec::with_capacity(timed.len());
  let mut free_at = 0u64;
  for (at, action) in timed {
    let delay_ms = at.saturating_sub(free_at);
    free_at = at.max(free_at) + action.duration_ms();
    steps.push(Step { delay_ms, action });
  }
  steps
}

fn action_of(input: &Input, down: &mut BTreeSet<u32>) -> Action {
  match input.clone() {
    Input::Tap { at, hold_ms } if hold_ms > 0 => Action::LongPress {
      x: at.0,
      y: at.1,
      hold_ms: hold_ms.min(MAX_HOLD_MS),
    },
    Input::Tap { at, .. } => Action::Tap { x: at.0, y: at.1 },
    Input::Swipe {
      from,
      to,
      duration_ms,
    } => Action::Swipe {
      x: from.0,
      y: from.1,
      to_x: to.0,
      to_y: to.1,
      duration_ms: duration_ms.min(MAX_SWIPE_MS),
    },
    Input::Scroll { from, to } => Action::Scroll {
      x: from.0,
      y: from.1,
      to_x: to.0,
      to_y: to.1,
    },
    Input::Pointer { phase, at, finger } => {
      let phase = match phase {
        PointerPhase::Down => {
          down.insert(finger);
          TouchPhase::Down
        }
        PointerPhase::Move => TouchPhase::Move,
        PointerPhase::Up | PointerPhase::Cancel => {
          down.remove(&finger);
          TouchPhase::Up
        }
      };
      Action::Touch {
        phase,
        x: at.0,
        y: at.1,
        finger,
      }
    }
    Input::Key {
      key,
      long_press,
      times,
    } => Action::Key {
      key,
      long_press,
      times: times.max(1),
    },
    Input::Text { text } => Action::Text {
      text: text.chars().take(MAX_TEXT_CHARS).collect(),
    },
  }
}

/// One finger from down to up with nothing else between, as one action:
/// a tap, a long press or a straight swipe. `None` when it is not one of
/// them. Gives the index of the last event it used.
fn gesture(events: &[(u64, Input)], start: usize, finger: u32) -> Option<(Action, usize)> {
  let (down_at, Input::Pointer { at: origin, .. }) = &events[start] else {
    return None;
  };
  let mut path = vec![*origin];
  for (index, (at, input)) in events.iter().enumerate().skip(start + 1) {
    let Input::Pointer {
      phase,
      at: point,
      finger: which,
    } = input
    else {
      return None;
    };
    if *which != finger {
      return None;
    }
    match phase {
      PointerPhase::Down => return None,
      PointerPhase::Move => path.push(*point),
      PointerPhase::Up | PointerPhase::Cancel => {
        path.push(*point);
        let held = at.saturating_sub(*down_at);
        return shape(&path, held).map(|action| (action, index));
      }
    }
  }
  None
}

/// What a finger's path was.
fn shape(path: &[(f64, f64)], held_ms: u64) -> Option<Action> {
  let first = *path.first()?;
  let last = *path.last()?;
  let moved = path
    .iter()
    .map(|p| (p.0 - first.0).abs().max((p.1 - first.1).abs()))
    .fold(0.0, f64::max);
  if moved < TAP_SLOP {
    return Some(if held_ms >= LONG_PRESS_MS {
      Action::LongPress {
        x: first.0,
        y: first.1,
        hold_ms: held_ms.min(MAX_HOLD_MS),
      }
    } else {
      Action::Tap {
        x: first.0,
        y: first.1,
      }
    });
  }
  let straight = path.iter().all(|p| off_line(*p, first, last) < LINE_SLOP);
  straight.then(|| Action::Swipe {
    x: first.0,
    y: first.1,
    to_x: last.0,
    to_y: last.1,
    duration_ms: held_ms.clamp(1, MAX_SWIPE_MS),
  })
}

/// How far a point is from the segment `a`–`b`.
fn off_line(p: (f64, f64), a: (f64, f64), b: (f64, f64)) -> f64 {
  let (dx, dy) = (b.0 - a.0, b.1 - a.1);
  let length = dx * dx + dy * dy;
  if length == 0.0 {
    return ((p.0 - a.0).powi(2) + (p.1 - a.1).powi(2)).sqrt();
  }
  let t = (((p.0 - a.0) * dx + (p.1 - a.1) * dy) / length).clamp(0.0, 1.0);
  let (x, y) = (a.0 + t * dx, a.1 + t * dy);
  ((p.0 - x).powi(2) + (p.1 - y).powi(2)).sqrt()
}

/// How long a recording has run, for a test.
#[cfg(test)]
fn elapsed(recorder: &Recorder, device_id: &str) -> Option<std::time::Duration> {
  recorder
    .lock()
    .get(device_id)
    .map(|session| session.started.elapsed())
}

#[cfg(test)]
mod tests {
  use super::*;

  fn pointer(phase: PointerPhase, x: f64, y: f64, finger: u32) -> Input {
    Input::Pointer {
      phase,
      at: (x, y),
      finger,
    }
  }

  #[test]
  fn a_finger_in_place_is_a_tap_or_a_long_press() {
    let tap = to_steps(&[
      (100, pointer(PointerPhase::Down, 0.5, 0.5, 0)),
      (180, pointer(PointerPhase::Up, 0.505, 0.5, 0)),
    ]);
    assert_eq!(tap.len(), 1);
    assert_eq!(tap[0].delay_ms, 100);
    assert_eq!(tap[0].action, Action::Tap { x: 0.5, y: 0.5 });

    let long = to_steps(&[
      (0, pointer(PointerPhase::Down, 0.2, 0.3, 0)),
      (900, pointer(PointerPhase::Up, 0.2, 0.3, 0)),
    ]);
    assert_eq!(
      long[0].action,
      Action::LongPress {
        x: 0.2,
        y: 0.3,
        hold_ms: 900
      }
    );
  }

  #[test]
  fn a_straight_drag_is_a_swipe_and_a_curve_stays_raw() {
    let swipe = to_steps(&[
      (0, pointer(PointerPhase::Down, 0.5, 0.8, 0)),
      (100, pointer(PointerPhase::Move, 0.5, 0.5, 0)),
      (200, pointer(PointerPhase::Up, 0.5, 0.2, 0)),
    ]);
    assert_eq!(
      swipe[0].action,
      Action::Swipe {
        x: 0.5,
        y: 0.8,
        to_x: 0.5,
        to_y: 0.2,
        duration_ms: 200
      }
    );

    let curve = to_steps(&[
      (0, pointer(PointerPhase::Down, 0.2, 0.2, 0)),
      (100, pointer(PointerPhase::Move, 0.8, 0.2, 0)),
      (200, pointer(PointerPhase::Up, 0.8, 0.8, 0)),
    ]);
    assert_eq!(curve.len(), 3);
    assert!(matches!(
      curve[1].action,
      Action::Touch {
        phase: TouchPhase::Move,
        ..
      }
    ));
    assert_eq!(curve[1].delay_ms, 100);
    assert_eq!(curve[2].delay_ms, 100);
  }

  #[test]
  fn two_fingers_stay_raw() {
    let steps = to_steps(&[
      (0, pointer(PointerPhase::Down, 0.3, 0.5, 0)),
      (10, pointer(PointerPhase::Down, 0.7, 0.5, 1)),
      (20, pointer(PointerPhase::Up, 0.7, 0.5, 1)),
      (30, pointer(PointerPhase::Up, 0.3, 0.5, 0)),
    ]);
    assert_eq!(steps.len(), 4);
    assert!(
      steps
        .iter()
        .all(|step| matches!(step.action, Action::Touch { .. }))
    );
  }

  #[test]
  fn delays_count_from_the_end_of_the_step_before() {
    let steps = to_steps(&[
      (
        0,
        Input::Swipe {
          from: (0.5, 0.9),
          to: (0.5, 0.1),
          duration_ms: 300,
        },
      ),
      (
        1000,
        Input::Key {
          key: "BACK".into(),
          long_press: false,
          times: 1,
        },
      ),
      (1000, Input::Text { text: "hi".into() }),
    ]);
    assert_eq!(
      steps.iter().map(|s| s.delay_ms).collect::<Vec<_>>(),
      [0, 700, 0]
    );
  }

  #[test]
  fn the_recorder_keeps_only_devices_that_record() {
    let recorder = Recorder::default();
    recorder.note("a", || panic!("nothing records, so nothing is built"));
    recorder.start("a", "now".into()).expect("start");
    assert!(recorder.start("a", "now".into()).is_err());
    assert!(elapsed(&recorder, "a").is_some());
    recorder.note("a", || Input::Tap {
      at: (0.1, 0.2),
      hold_ms: 0,
    });
    recorder.note("b", || panic!("b does not record"));
    assert_eq!(recorder.list()[0].events, 1);
    let steps = recorder.stop("a").expect("stop");
    assert_eq!(steps[0].action, Action::Tap { x: 0.1, y: 0.2 });
    assert!(recorder.stop("a").is_err());
    recorder.note("a", || panic!("stopped"));
  }
}
