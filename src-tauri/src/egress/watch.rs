//! The route timer. Each minute, for the live devices with a route:
//!
//! - a background check of each route whose last check is older than
//!   [`CHECK_EVERY`], so encrypted DNS follows what the route can do now;
//! - the hand-over of launch credentials an instance still uses;
//! - a look at each running guest's guards, which a guest reboot or a
//!   snapshot load removes, and a new apply when they are gone.

use super::library;
use super::service::{CHECK_EVERY, check_soon, hand_over};
use crate::device::{Device, DeviceStatus};
use std::collections::BTreeSet;
use std::time::Duration;

const TICK: Duration = Duration::from_secs(60);

/// Start the timer. Called once, at app start.
pub fn start() {
  tauri::async_runtime::spawn(async {
    let mut timer = tokio::time::interval(TICK);
    timer.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    // The first tick is at once; the app has just started and adopted its
    // devices, which have their own calls.
    timer.tick().await;
    loop {
      timer.tick().await;
      tick(&super::events::fleet()).await;
    }
  });
}

async fn tick(fleet: &[Device]) {
  let live: Vec<&Device> = fleet.iter().filter(|d| d.status.is_active()).collect();
  check_soon(due_routes(&live));
  for device in live.iter().filter(|d| d.status == DeviceStatus::Running) {
    hand_over(device).await;
    super::guest::look(device).await;
  }
}

/// Routes the devices use whose last check is old.
fn due_routes(devices: &[&Device]) -> BTreeSet<String> {
  library().read(|lib| {
    devices
      .iter()
      .filter_map(|device| lib.assignments.get(&device.id))
      .filter(|id| lib.find(id).is_some_and(|r| r.check_due(CHECK_EVERY)))
      .cloned()
      .collect()
  })
}
