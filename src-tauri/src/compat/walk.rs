//! Phones that move: one task for each walk, about one step a second.

use super::engine::{Engine, blocking};
use super::host::Change;
use crate::phones::made::Near;
use crate::phones::model::{Failure, Move, MovementAction, MovementState, Phone, Track};
use crate::phones::movement;
use crate::phones::values;
use serde_json::{Value, json};
use std::sync::Arc;
use std::time::{Duration, Instant};

const STEP: Duration = Duration::from_secs(1);

impl Engine {
  /// Let the place of a phone follow a track, from its start.
  pub async fn move_phone(
    self: &Arc<Self>,
    id: &str,
    track: Track,
    speed: f64,
    repeat: bool,
  ) -> Result<Phone, Failure> {
    self.phones.find(id)?;
    let (read, track) = blocking(move || (movement::read(&track), track)).await?;
    let number = self.walks.begin(id, &track, read?, speed, repeat)?;
    self.walk_on(id, number, 0.0, &mut Near::new(id)).await;
    self.go(id, number);
    self.tell_phone(id);
    self.phone(id)
  }

  pub async fn control_movement(
    self: &Arc<Self>,
    id: &str,
    action: MovementAction,
    speed: Option<f64>,
  ) -> Result<Phone, Failure> {
    self.phones.find(id)?;
    if let Some(number) = self.walks.control(id, action, speed)? {
      self.go(id, number);
    }
    if action != MovementAction::Play {
      self.stand_still(id).await;
    }
    self.tell_phone(id);
    self.phone(id)
  }

  pub fn track_of(&self, id: &str) -> Vec<[f64; 2]> {
    self.walks.line(id)
  }

  fn go(self: &Arc<Self>, id: &str, number: u64) {
    let (engine, id) = (self.clone(), id.to_string());
    tauri::async_runtime::spawn(async move {
      let mut near = Near::new(&id);
      let mut last = Instant::now();
      loop {
        tokio::time::sleep(STEP).await;
        let now = Instant::now();
        let seconds = now.duration_since(last).as_secs_f64();
        last = now;
        if !engine.walk_on(&id, number, seconds, &mut near).await {
          return;
        }
      }
    });
  }

  /// One step of a walk. False when it is over.
  async fn walk_on(&self, id: &str, number: u64, seconds: f64, near: &mut Near) -> bool {
    let Ok(phone) = self.phones.find(id) else {
      self.walks.stop(id);
      return false;
    };
    let before = values::get(&phone.device(), "place")
      .cloned()
      .unwrap_or_else(|| json!({}));
    let Some((place, movement)) = self.walks.step(id, number, seconds, &before, near) else {
      return false;
    };
    self.phones.note_place(id, &place);
    self.bring_all(id).await;
    let goes_on = movement.state == MovementState::Playing;
    if let Some(host) = self.host() {
      host.tell(Change::PhoneMoved(Box::new(Move {
        id: id.to_string(),
        place,
        movement,
      })));
    }
    if !goes_on {
      self.save_place().await;
      self.tell_phone(id);
    }
    goes_on
  }

  /// The phone stays where it is.
  async fn stand_still(&self, id: &str) {
    let Ok(phone) = self.phones.find(id) else {
      return;
    };
    if let Some(mut place) = values::get(&phone.device(), "place").cloned() {
      place["speed"] = Value::from(0.0);
      self.phones.note_place(id, &place);
    }
    self.bring_all(id).await;
    self.save_place().await;
  }

  async fn save_place(&self) {
    let phones = self.phones.clone();
    if let Ok(Err(failure)) = blocking(move || phones.flush()).await {
      log::warn!("the place of a phone was not saved: {failure}");
    }
  }
}
