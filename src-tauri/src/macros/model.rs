//! What a macro is: a name, an optional shortcut, and a list of steps.
//!
//! Every position is a fraction of the screen, from 0 to 1 on each axis, as
//! the screen is at the time the step plays. So one macro plays on every
//! screen size and in every rotation.

use serde::{Deserialize, Serialize};

/// The longest touch hold of one step, in milliseconds.
pub const MAX_HOLD_MS: u64 = crate::stream::input::MAX_HOLD_MS;
/// The longest swipe of one step, in milliseconds.
pub const MAX_SWIPE_MS: u64 = crate::stream::input::MAX_SWIPE_MS;
/// The longest delay or wait of one step: one hour.
pub const MAX_DELAY_MS: u64 = 3_600_000;
/// The most steps one macro has.
pub const MAX_STEPS: usize = 10_000;
/// The longest text of one step.
pub const MAX_TEXT_CHARS: usize = 2_000;
/// The longest shell command of one step.
pub const MAX_COMMAND_BYTES: usize = 8 * 1024;
/// The longest macro name.
pub const MAX_NAME_CHARS: usize = 100;
/// How long a wheel scroll takes on the device: five moves 8 ms apart, then a
/// rest of 80 ms ([`crate::stream::input`]).
pub const SCROLL_MS: u64 = 120;

/// A saved macro.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Macro {
  pub id: String,
  pub name: String,
  pub steps: Vec<Step>,
  /// A key combination such as `Ctrl+Shift+1` that plays the macro on the
  /// focused device.
  #[serde(default)]
  pub shortcut: Option<String>,
  pub created_at: String,
  pub updated_at: String,
}

/// One step: wait `delay_ms`, then do `action`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Step {
  #[serde(default)]
  pub delay_ms: u64,
  #[serde(flatten)]
  pub action: Action,
}

/// One finger's phase in a raw touch step.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum TouchPhase {
  Down,
  Move,
  Up,
}

/// What a step does.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(
  tag = "kind",
  rename_all = "camelCase",
  rename_all_fields = "camelCase"
)]
pub enum Action {
  Tap {
    x: f64,
    y: f64,
  },
  LongPress {
    x: f64,
    y: f64,
    hold_ms: u64,
  },
  Swipe {
    x: f64,
    y: f64,
    to_x: f64,
    to_y: f64,
    duration_ms: u64,
  },
  Scroll {
    x: f64,
    y: f64,
    to_x: f64,
    to_y: f64,
  },
  /// One phase of a recorded finger, for gestures that are not a tap, a long
  /// press or a straight swipe.
  Touch {
    phase: TouchPhase,
    x: f64,
    y: f64,
    #[serde(default)]
    finger: u32,
  },
  Key {
    key: String,
    #[serde(default)]
    long_press: bool,
    #[serde(default = "one")]
    times: u32,
  },
  Text {
    text: String,
  },
  Wait {
    ms: u64,
  },
  LaunchApp {
    package: String,
  },
  Shell {
    command: String,
  },
  Screenshot,
}

fn one() -> u32 {
  1
}

impl Action {
  /// How long the action itself takes at 1x, before the next step's delay.
  pub fn duration_ms(&self) -> u64 {
    match self {
      Self::LongPress { hold_ms, .. } => *hold_ms,
      Self::Swipe { duration_ms, .. } => *duration_ms,
      Self::Scroll { .. } => SCROLL_MS,
      Self::Wait { ms } => *ms,
      _ => 0,
    }
  }

  /// The same action with its own time divided by `speed`.
  pub fn at_speed(&self, speed: f64) -> Self {
    let scale = |ms: u64| ((ms as f64) / speed).round().max(0.0) as u64;
    match self.clone() {
      Self::LongPress { x, y, hold_ms } => Self::LongPress {
        x,
        y,
        hold_ms: scale(hold_ms).max(1),
      },
      Self::Swipe {
        x,
        y,
        to_x,
        to_y,
        duration_ms,
      } => Self::Swipe {
        x,
        y,
        to_x,
        to_y,
        duration_ms: scale(duration_ms),
      },
      Self::Wait { ms } => Self::Wait { ms: scale(ms) },
      other => other,
    }
  }

  /// The points of the action, to check they are on the screen.
  fn points(&self) -> Vec<(f64, f64)> {
    match self {
      Self::Tap { x, y } | Self::LongPress { x, y, .. } | Self::Touch { x, y, .. } => {
        vec![(*x, *y)]
      }
      Self::Swipe {
        x, y, to_x, to_y, ..
      }
      | Self::Scroll { x, y, to_x, to_y } => vec![(*x, *y), (*to_x, *to_y)],
      _ => Vec::new(),
    }
  }
}

/// A step that cannot be played, with the reason in plain words.
pub fn check_step(index: usize, step: &Step) -> Result<(), String> {
  let at = format!("Step {}", index + 1);
  if step.delay_ms > MAX_DELAY_MS {
    return Err(format!("{at}: the delay is longer than one hour."));
  }
  for (x, y) in step.action.points() {
    if !(0.0..=1.0).contains(&x) || !(0.0..=1.0).contains(&y) {
      return Err(format!(
        "{at}: a position must be a fraction of the screen, from 0 to 1."
      ));
    }
  }
  match &step.action {
    Action::LongPress { hold_ms, .. } if *hold_ms == 0 || *hold_ms > MAX_HOLD_MS => Err(format!(
      "{at}: a long press holds from 1 to {MAX_HOLD_MS} ms."
    )),
    Action::Swipe { duration_ms, .. } if *duration_ms > MAX_SWIPE_MS => {
      Err(format!("{at}: a swipe takes at most {MAX_SWIPE_MS} ms."))
    }
    Action::Wait { ms } if *ms > MAX_DELAY_MS => Err(format!("{at}: a wait is at most one hour.")),
    Action::Key { key, times, .. } => {
      if key.trim().is_empty() {
        Err(format!("{at}: the key has no name."))
      } else if *times == 0 || *times > crate::stream::input::MAX_KEY_REPEAT {
        Err(format!(
          "{at}: a key is pressed from 1 to {} times.",
          crate::stream::input::MAX_KEY_REPEAT
        ))
      } else {
        Ok(())
      }
    }
    Action::Text { text } if text.is_empty() || text.chars().count() > MAX_TEXT_CHARS => Err(
      format!("{at}: the text has from 1 to {MAX_TEXT_CHARS} characters."),
    ),
    Action::LaunchApp { package } if package.trim().is_empty() => {
      Err(format!("{at}: the app has no package name."))
    }
    Action::Shell { command } if command.trim().is_empty() || command.len() > MAX_COMMAND_BYTES => {
      Err(format!(
        "{at}: the command has from 1 to {MAX_COMMAND_BYTES} bytes."
      ))
    }
    _ => Ok(()),
  }
}

/// Check a whole macro before it is saved or played.
pub fn check_macro(name: &str, steps: &[Step]) -> Result<(), String> {
  let name = name.trim();
  if name.is_empty() {
    return Err("The macro has no name.".to_string());
  }
  if name.chars().count() > MAX_NAME_CHARS {
    return Err(format!(
      "The name is longer than {MAX_NAME_CHARS} characters."
    ));
  }
  if steps.len() > MAX_STEPS {
    return Err(format!("A macro has at most {MAX_STEPS} steps."));
  }
  steps
    .iter()
    .enumerate()
    .try_for_each(|(index, step)| check_step(index, step))
}

/// How many times a macro plays.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
  tag = "mode",
  rename_all = "camelCase",
  rename_all_fields = "camelCase"
)]
pub enum Repeat {
  /// This many times, at least one.
  Times { count: u32 },
  /// Until it is stopped.
  Forever,
  /// Loops start until this much time has gone.
  For { ms: u64 },
}

/// The slowest and fastest speed.
pub const MIN_SPEED: f64 = 0.25;
pub const MAX_SPEED: f64 = 4.0;
/// The most loops of a counted repeat.
pub const MAX_LOOPS: u32 = 100_000;

/// How a macro plays.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlayOptions {
  #[serde(default = "normal_speed")]
  pub speed: f64,
  #[serde(default = "once")]
  pub repeat: Repeat,
  /// A pause between loops, in real time: the speed does not change it.
  #[serde(default)]
  pub gap_ms: u64,
}

fn normal_speed() -> f64 {
  1.0
}

fn once() -> Repeat {
  Repeat::Times { count: 1 }
}

impl Default for PlayOptions {
  fn default() -> Self {
    Self {
      speed: 1.0,
      repeat: once(),
      gap_ms: 0,
    }
  }
}

impl PlayOptions {
  pub fn check(&self) -> Result<(), String> {
    if !self.speed.is_finite() || !(MIN_SPEED..=MAX_SPEED).contains(&self.speed) {
      return Err(format!(
        "The speed must be from {MIN_SPEED}x to {MAX_SPEED}x."
      ));
    }
    if self.gap_ms > MAX_DELAY_MS {
      return Err("The pause between loops is at most one hour.".to_string());
    }
    match self.repeat {
      Repeat::Times { count } if count == 0 || count > MAX_LOOPS => {
        Err(format!("A macro repeats from 1 to {MAX_LOOPS} times."))
      }
      Repeat::For { ms: 0 } => Err("Play for more than 0 ms.".to_string()),
      _ => Ok(()),
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use serde_json::json;

  #[test]
  fn steps_read_and_write_as_flat_json() {
    let step: Step = serde_json::from_value(json!({
      "delayMs": 250, "kind": "swipe", "x": 0.5, "y": 0.8, "toX": 0.5, "toY": 0.2, "durationMs": 300
    }))
    .expect("parse");
    assert_eq!(step.delay_ms, 250);
    assert_eq!(step.action.duration_ms(), 300);
    let back = serde_json::to_value(&step).expect("write");
    assert_eq!(back["kind"], "swipe");
    assert_eq!(back["toY"], 0.2);

    let key: Step = serde_json::from_value(json!({"kind": "key", "key": "HOME"})).expect("key");
    assert_eq!(
      key.action,
      Action::Key {
        key: "HOME".into(),
        long_press: false,
        times: 1
      }
    );
    let shot: Step = serde_json::from_value(json!({"kind": "screenshot"})).expect("shot");
    assert_eq!(shot.action, Action::Screenshot);
  }

  #[test]
  fn positions_must_be_on_the_screen() {
    let step = |x: f64| Step {
      delay_ms: 0,
      action: Action::Tap { x, y: 0.5 },
    };
    assert!(check_step(0, &step(0.0)).is_ok());
    assert!(check_step(0, &step(1.0)).is_ok());
    assert!(check_step(0, &step(1.2)).is_err());
    assert!(check_step(0, &step(-0.1)).is_err());
  }

  #[test]
  fn options_are_bounded() {
    let mut options = PlayOptions::default();
    assert!(options.check().is_ok());
    options.speed = 0.1;
    assert!(options.check().is_err());
    options.speed = 4.0;
    assert!(options.check().is_ok());
    options.repeat = Repeat::Times { count: 0 };
    assert!(options.check().is_err());
    options.repeat = Repeat::For { ms: 0 };
    assert!(options.check().is_err());
  }

  #[test]
  fn speed_divides_the_time_of_an_action() {
    let swipe = Action::Swipe {
      x: 0.1,
      y: 0.1,
      to_x: 0.9,
      to_y: 0.9,
      duration_ms: 300,
    };
    assert_eq!(swipe.at_speed(2.0).duration_ms(), 150);
    assert_eq!(swipe.at_speed(0.25).duration_ms(), 1200);
    let hold = Action::LongPress {
      x: 0.5,
      y: 0.5,
      hold_ms: 1,
    };
    assert_eq!(hold.at_speed(4.0).duration_ms(), 1, "a hold stays a hold");
  }
}
