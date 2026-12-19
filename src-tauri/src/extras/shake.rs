//! Shake: a short burst of strong sideways acceleration that apps read as a
//! shake, then the reading from before.
//!
//! Shake detectors watch the size of the acceleration vector. The common
//! one calls a sample "accelerating" above 13 m/s² and a shake when most of
//! the samples in half a second accelerate. So the burst holds the x axis
//! [`PEAK`] away from its reading for [`STEPS`] steps of [`STEP`], each step
//! the other way, which is about 0.7 s above 24 m/s².

use crate::console::{ConsoleError, ConsoleTarget, Verb, pool};
use crate::widgets::sensors;
use std::time::Duration;

/// The accelerometer as the console names it.
pub const SENSOR: &str = "acceleration";
/// How far each step moves the x axis, in m/s².
pub const PEAK: f64 = 24.0;
/// Steps in one shake.
pub const STEPS: usize = 14;
/// Time between steps.
pub const STEP: Duration = Duration::from_millis(50);

/// The readings of one shake, from the reading `before` it. Pure.
pub fn burst(before: &[f64]) -> Vec<Vec<f64>> {
  (0..STEPS)
    .map(|step| {
      let sign = if step % 2 == 0 { 1.0 } else { -1.0 };
      let mut values = before.to_vec();
      if let Some(x) = values.first_mut() {
        *x += sign * PEAK;
      }
      values
    })
    .collect()
}

/// Shake the device, and put the accelerometer back where it was.
pub async fn shake(target: &ConsoleTarget, device: &str) -> Result<(), ConsoleError> {
  let before = sensors::get(target, device, SENSOR).await?.values;
  let mut outcome = Ok(());
  for values in burst(&before) {
    let verb = Verb::SensorSet {
      name: SENSOR.to_string(),
      values,
    };
    if let Err(error) = pool().execute(target, &verb).await {
      outcome = Err(error);
      break;
    }
    tokio::time::sleep(STEP).await;
  }
  // The reading goes back even when a step failed, so the device does not
  // stay tilted.
  let restore = Verb::SensorSet {
    name: SENSOR.to_string(),
    values: before,
  };
  pool().execute(target, &restore).await?;
  outcome
}

#[cfg(test)]
mod tests {
  use super::*;

  fn magnitude(values: &[f64]) -> f64 {
    values.iter().map(|v| v * v).sum::<f64>().sqrt()
  }

  #[test]
  fn every_step_accelerates_and_the_steps_change_direction() {
    let before = [0.0, 9.81, 0.0];
    let steps = burst(&before);
    assert_eq!(steps.len(), STEPS);
    let threshold = 13.0;
    assert!(steps.iter().all(|step| magnitude(step) > threshold));
    for pair in steps.windows(2) {
      assert!(pair[0][0].signum() != pair[1][0].signum(), "{pair:?}");
    }
    assert!(steps.iter().all(|step| step[1] == 9.81 && step[2] == 0.0));
    let held = STEP * u32::try_from(STEPS).expect("steps");
    assert!(held >= Duration::from_millis(500), "{held:?}");
  }

  #[test]
  fn a_device_lying_flat_shakes_too() {
    let steps = burst(&[0.0, 0.0, 9.81]);
    assert!(steps.iter().all(|step| magnitude(step) > 13.0));
  }
}
