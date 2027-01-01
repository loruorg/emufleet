//! Lets the place of a phone follow a track.
//!
//! A phone moves as one: all its open apps hear the same steps, and an app that
//! opens on the way starts where the phone is. So EmuFleet counts the time of
//! the track, and not each app.

use super::made::{Near, round_degrees};
use super::model::{Failure, FailureKind, Movement, MovementAction, MovementState, Track};
use crate::geo::preview::{MAX_PREVIEW_POINTS, downsample};
use crate::geo::route::{
  MAX_SPEED_MULTIPLIER, MIN_SPEED_MULTIPLIER, Plan, PlaybackOptions, Route, RouteFormat,
  RoutePoint, plan,
};
use crate::geo::{GeoError, GeoErrorKind, gpx};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::path::Path;
use std::sync::{Mutex, MutexGuard, PoisonError};

/// Every phone that moves.
#[derive(Debug, Default)]
pub struct Walks {
  all: Mutex<HashMap<String, Walk>>,
}

#[derive(Debug)]
struct Walk {
  /// Tells the task of this walk from one of an earlier walk.
  number: u64,
  file: Option<String>,
  name: Option<String>,
  plan: Plan,
  line: Vec<[f64; 2]>,
  state: MovementState,
  speed: f64,
  repeat: bool,
  elapsed: f64,
}

impl From<GeoError> for Failure {
  fn from(error: GeoError) -> Self {
    let kind = match error.kind {
      GeoErrorKind::UnreadableFile => FailureKind::NotFound,
      _ => FailureKind::Invalid,
    };
    Self::new(kind, error.message)
  }
}

fn check_speed(speed: f64) -> Result<f64, Failure> {
  if (MIN_SPEED_MULTIPLIER..=MAX_SPEED_MULTIPLIER).contains(&speed) {
    return Ok(speed);
  }
  Err(Failure::new(
    FailureKind::Invalid,
    format!("The speed is {speed}. It must be {MIN_SPEED_MULTIPLIER} to {MAX_SPEED_MULTIPLIER}."),
  ))
}

/// Read a track and make the steps of each second. It waits for the disk.
pub fn read(track: &Track) -> Result<(Route, Plan), Failure> {
  let mut options = PlaybackOptions::default();
  let route = match track {
    Track::File { file } => gpx::load(Path::new(file))?,
    Track::Points {
      points,
      meters_per_second,
    } => {
      if points.len() < 2 {
        return Err(Failure::new(
          FailureKind::Invalid,
          "A way needs 2 points or more.",
        ));
      }
      options.default_speed_mps = *meters_per_second;
      let point = |[latitude, longitude]: &[f64; 2]| RoutePoint {
        latitude: *latitude,
        longitude: *longitude,
        altitude: None,
        timestamp: None,
      };
      Route {
        name: None,
        source: None,
        format: RouteFormat::Gpx,
        points: points.iter().map(point).collect(),
        warnings: Vec::new(),
      }
    }
  };
  let plan = plan(&route, &options)?;
  Ok((route, plan))
}

impl Walk {
  fn view(&self) -> Movement {
    Movement {
      file: self.file.clone(),
      name: self.name.clone(),
      state: self.state,
      speed: self.speed,
      repeat: self.repeat,
      elapsed: self.elapsed,
      total: self.plan.total_seconds,
      distance: self.plan.distance_metres,
    }
  }

  /// Where the phone is now, on top of the place that it had.
  fn place(&self, before: &Value, near: &mut Near) -> Value {
    let samples = &self.plan.samples;
    let last = samples.len().saturating_sub(1);
    let index = if self.state == MovementState::Finished {
      last
    } else {
      (self.elapsed as usize).min(last)
    };
    let sample = &samples[index];
    let moves = self.state == MovementState::Playing;
    let mut place = before.clone();
    place["latitude"] = json!(round_degrees(sample.latitude));
    place["longitude"] = json!(round_degrees(sample.longitude));
    if let Some(altitude) = sample.altitude {
      place["altitude"] = json!(altitude);
    }
    place["bearing"] = json!(sample.bearing_degrees.round());
    let speed = if moves {
      sample.speed_mps * self.speed
    } else {
      0.0
    };
    place["speed"] = json!((speed * 100.0).round() / 100.0);
    place["accuracy"] = json!(near.accuracy());
    place
  }
}

impl Walks {
  fn lock(&self) -> MutexGuard<'_, HashMap<String, Walk>> {
    self.all.lock().unwrap_or_else(PoisonError::into_inner)
  }

  pub fn movement(&self, phone: &str) -> Option<Movement> {
    self.lock().get(phone).map(Walk::view)
  }

  /// The line on a map: latitude and longitude.
  pub fn line(&self, phone: &str) -> Vec<[f64; 2]> {
    self
      .lock()
      .get(phone)
      .map(|walk| walk.line.clone())
      .unwrap_or_default()
  }

  /// Begin a walk in the place of an earlier one. Answers its number.
  pub fn begin(
    &self,
    phone: &str,
    track: &Track,
    (route, plan): (Route, Plan),
    speed: f64,
    repeat: bool,
  ) -> Result<u64, Failure> {
    let line = downsample(&route.points, MAX_PREVIEW_POINTS);
    let mut all = self.lock();
    let number = all.get(phone).map_or(1, |walk| walk.number + 1);
    let walk = Walk {
      number,
      file: match track {
        Track::File { file } => Some(file.clone()),
        Track::Points { .. } => None,
      },
      name: route.name,
      line: line
        .iter()
        .map(|point| [point.latitude, point.longitude])
        .collect(),
      plan,
      state: MovementState::Playing,
      speed: check_speed(speed)?,
      repeat,
      elapsed: 0.0,
    };
    all.insert(phone.to_string(), walk);
    Ok(number)
  }

  /// Answers the number of the walk when it has to go on.
  pub fn control(
    &self,
    phone: &str,
    action: MovementAction,
    speed: Option<f64>,
  ) -> Result<Option<u64>, Failure> {
    let speed = speed.map(check_speed).transpose()?;
    let mut all = self.lock();
    if action == MovementAction::Stop {
      all.remove(phone);
      return Ok(None);
    }
    let walk = all
      .get_mut(phone)
      .ok_or_else(|| Failure::new(FailureKind::NotFound, "This phone follows no track now."))?;
    walk.speed = speed.unwrap_or(walk.speed);
    if action == MovementAction::Pause {
      if walk.state == MovementState::Playing {
        walk.state = MovementState::Paused;
      }
      return Ok(None);
    }
    if walk.state == MovementState::Playing {
      return Ok(None);
    }
    if walk.state == MovementState::Finished {
      walk.elapsed = 0.0;
    }
    walk.state = MovementState::Playing;
    walk.number += 1;
    Ok(Some(walk.number))
  }

  /// Go on for `seconds` of this computer. `None` when this walk is over or
  /// another one has taken its place.
  pub fn step(
    &self,
    phone: &str,
    number: u64,
    seconds: f64,
    before: &Value,
    near: &mut Near,
  ) -> Option<(Value, Movement)> {
    let mut all = self.lock();
    let walk = all
      .get_mut(phone)
      .filter(|walk| walk.number == number && walk.state == MovementState::Playing)?;
    walk.elapsed += seconds * walk.speed;
    let total = walk.plan.total_seconds;
    if walk.elapsed >= total {
      if walk.repeat && total > 0.0 {
        walk.elapsed %= total;
      } else {
        walk.elapsed = total;
        walk.state = MovementState::Finished;
      }
    }
    Some((walk.place(before, near), walk.view()))
  }

  pub fn stop(&self, phone: &str) {
    self.lock().remove(phone);
  }

  /// True when a phone moved.
  pub fn stop_all(&self) -> bool {
    let mut all = self.lock();
    let moved = !all.is_empty();
    all.clear();
    moved
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  fn walk(repeat: bool, speed: f64) -> (Walks, u64) {
    let walks = Walks::default();
    // About 111 m to the north, at 1.5 m/s.
    let track = Track::Points {
      points: vec![[50.0, 8.0], [50.001, 8.0]],
      meters_per_second: 1.5,
    };
    let read = read(&track).expect("track");
    let number = walks.begin("p", &track, read, speed, repeat).expect("walk");
    (walks, number)
  }

  fn step(walks: &Walks, number: u64, seconds: f64) -> Option<(Value, Movement)> {
    let before = json!({ "latitude": 1.0, "longitude": 1.0, "altitude": 7.0, "is_on": true });
    walks.step("p", number, seconds, &before, &mut Near::new("a"))
  }

  #[test]
  fn a_way_between_two_points_has_steps_speed_and_an_end() {
    let (walks, number) = walk(false, 1.0);
    assert_eq!(walks.line("p").len(), 2);
    let (place, movement) = step(&walks, number, 10.0).expect("step");
    let latitude = place["latitude"].as_f64().expect("latitude");
    assert!((50.000_1..50.000_2).contains(&latitude), "{latitude}");
    assert_eq!(
      (&place["speed"], &place["bearing"]),
      (&json!(1.5), &json!(0.0))
    );
    assert_eq!(
      (&place["altitude"], &place["is_on"]),
      (&json!(7.0), &json!(true))
    );
    assert!((70.0..80.0).contains(&movement.total) && movement.file.is_none());
    let (place, movement) = step(&walks, number, 100.0).expect("end");
    assert_eq!(movement.state, MovementState::Finished);
    assert_eq!(
      (&place["latitude"], &place["speed"]),
      (&json!(50.001), &json!(0.0))
    );
    assert!(step(&walks, number, 1.0).is_none());
  }

  #[test]
  fn a_walk_repeats_pauses_and_changes_its_speed() {
    let (walks, number) = walk(true, 2.0);
    let (_, movement) = step(&walks, number, 40.0).expect("lap");
    assert_eq!(movement.state, MovementState::Playing);
    assert!(movement.elapsed < 10.0, "{movement:?}");
    let control = |action, speed| walks.control("p", action, speed);
    assert_eq!(control(MovementAction::Pause, None), Ok(None));
    assert!(step(&walks, number, 1.0).is_none());
    let next = control(MovementAction::Play, Some(0.5)).expect("play");
    assert_eq!(next, Some(number + 1));
    // The task of before the pause has nothing to do any more.
    assert!(step(&walks, number, 1.0).is_none());
    assert_eq!(walks.movement("p").expect("movement").speed, 0.5);
    assert!(control(MovementAction::Play, Some(50.0)).is_err());
    assert_eq!(control(MovementAction::Stop, None), Ok(None));
    assert!(control(MovementAction::Play, None).is_err());
    assert!(walks.line("p").is_empty() && !walks.stop_all());
  }

  #[test]
  fn a_way_needs_two_points_and_a_file_that_is_there() {
    let one = Track::Points {
      points: vec![[1.0, 1.0]],
      meters_per_second: 1.0,
    };
    assert_eq!(read(&one).expect_err("one").kind, FailureKind::Invalid);
    let gone = Track::File {
      file: "/nowhere/way.gpx".into(),
    };
    assert_eq!(read(&gone).expect_err("gone").kind, FailureKind::NotFound);
  }
}
