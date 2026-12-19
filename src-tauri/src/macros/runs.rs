//! Runs: one macro playing on one or more devices, each on its own clock.
//!
//! A device plays one macro at a time. Each device of a run ends on its own:
//! a device that stops does not stop the others.

use super::engine::{self, End, Progress, Target};
use super::model::{Macro, PlayOptions};
use serde::Serialize;
use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};
use tokio::sync::watch;

/// How many finished runs the status keeps.
pub const KEEP_FINISHED: usize = 20;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum PlayState {
  Playing,
  Done,
  Stopped,
  Failed,
}

/// One device of a run.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DeviceRun {
  pub device_id: String,
  pub state: PlayState,
  /// From 0.
  pub loop_index: u32,
  /// From 0.
  pub step_index: usize,
  pub step_count: usize,
  /// How many loops the run plays, when that is a count.
  pub loops: Option<u32>,
  pub error: Option<String>,
}

/// A run, as the UI and the API show it.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Run {
  pub id: String,
  pub macro_id: String,
  pub macro_name: String,
  pub options: PlayOptions,
  /// RFC 3339.
  pub started_at: String,
  pub devices: Vec<DeviceRun>,
}

impl Run {
  pub fn active(&self) -> bool {
    self
      .devices
      .iter()
      .any(|device| device.state == PlayState::Playing)
  }
}

/// A change to one device of a run: the payload of the `macro-device` event.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DeviceEvent {
  pub run_id: String,
  pub macro_id: String,
  pub macro_name: String,
  pub device: DeviceRun,
}

/// Hears every change.
pub type Listener = Arc<dyn Fn(&DeviceEvent) + Send + Sync>;

struct Entry {
  run: Run,
  /// One stop flag for each device.
  stops: HashMap<String, watch::Sender<bool>>,
  /// Order of start, to drop the oldest finished runs.
  serial: u64,
}

#[derive(Default)]
pub struct Runs {
  inner: Mutex<Inner>,
}

#[derive(Default)]
struct Inner {
  runs: HashMap<String, Entry>,
  serial: u64,
}

impl Runs {
  /// Start `item` on each device. `target` makes the target for a device id.
  /// Refused when a device already plays, or the macro has no steps.
  pub fn start(
    &'static self,
    item: &Macro,
    device_ids: &[String],
    options: PlayOptions,
    started_at: String,
    target: impl Fn(&str) -> Arc<dyn Target>,
    listener: Listener,
  ) -> Result<Run, String> {
    options.check()?;
    if item.steps.is_empty() {
      return Err(format!("{} has no steps.", item.name));
    }
    let mut ids: Vec<String> = Vec::new();
    for id in device_ids {
      if !ids.contains(id) {
        ids.push(id.clone());
      }
    }
    if ids.is_empty() {
      return Err("Pick at least one running device.".to_string());
    }

    let mut inner = self.lock();
    for entry in inner.runs.values() {
      for device in &entry.run.devices {
        if device.state == PlayState::Playing && ids.contains(&device.device_id) {
          return Err(format!(
            "{} already plays {} there. Stop it first.",
            device.device_id, entry.run.macro_name
          ));
        }
      }
    }

    let loops = match options.repeat {
      super::model::Repeat::Times { count } => Some(count),
      _ => None,
    };
    let run = Run {
      id: uuid::Uuid::new_v4().to_string(),
      macro_id: item.id.clone(),
      macro_name: item.name.clone(),
      options,
      started_at,
      devices: ids
        .iter()
        .map(|id| DeviceRun {
          device_id: id.clone(),
          state: PlayState::Playing,
          loop_index: 0,
          step_index: 0,
          step_count: item.steps.len(),
          loops,
          error: None,
        })
        .collect(),
    };
    let mut stops = HashMap::new();
    let mut flags = HashMap::new();
    for id in &ids {
      let (stop, stopped) = watch::channel(false);
      stops.insert(id.clone(), stop);
      flags.insert(id.clone(), stopped);
    }
    inner.serial += 1;
    let serial = inner.serial;
    inner.runs.insert(
      run.id.clone(),
      Entry {
        run: run.clone(),
        stops,
        serial,
      },
    );
    prune(&mut inner);
    drop(inner);

    for device in &run.devices {
      listener(&event(&run, device.clone()));
    }
    let steps = Arc::new(item.steps.clone());
    for id in ids {
      let device_target = target(&id);
      let Some(stopped) = flags.remove(&id) else {
        continue;
      };
      let steps = Arc::clone(&steps);
      let listener = Arc::clone(&listener);
      let run_id = run.id.clone();
      tokio::spawn(async move {
        let progress_listener = Arc::clone(&listener);
        let progress_run = run_id.clone();
        let progress_id = id.clone();
        let end = engine::play(&steps, options, &*device_target, stopped, move |at| {
          self.update(&progress_run, &progress_id, &progress_listener, |device| {
            apply(device, at);
          });
        })
        .await;
        self.update(&run_id, &id, &listener, |device| finish(device, &end));
      });
    }
    Ok(run)
  }

  /// Stop runs. With a run id, that run. With device ids, what plays there.
  /// With neither, every run. Gives how many devices were told to stop.
  pub fn stop(&self, run_id: Option<&str>, device_ids: &[String]) -> usize {
    let inner = self.lock();
    let mut told = 0;
    for entry in inner.runs.values() {
      if run_id.is_some_and(|id| id != entry.run.id) {
        continue;
      }
      for device in &entry.run.devices {
        if device.state != PlayState::Playing
          || (!device_ids.is_empty() && !device_ids.contains(&device.device_id))
        {
          continue;
        }
        if let Some(stop) = entry.stops.get(&device.device_id) {
          let _ = stop.send(true);
          told += 1;
        }
      }
    }
    told
  }

  pub fn list(&self) -> Vec<Run> {
    let inner = self.lock();
    let mut entries: Vec<&Entry> = inner.runs.values().collect();
    entries.sort_by_key(|entry| std::cmp::Reverse(entry.serial));
    entries.into_iter().map(|entry| entry.run.clone()).collect()
  }

  pub fn get(&self, run_id: &str) -> Option<Run> {
    self.lock().runs.get(run_id).map(|entry| entry.run.clone())
  }

  /// Change one device of a run while it plays, and tell the listener.
  fn update(
    &self,
    run_id: &str,
    device_id: &str,
    listener: &Listener,
    change: impl FnOnce(&mut DeviceRun),
  ) {
    let sent = {
      let mut inner = self.lock();
      let Some(entry) = inner.runs.get_mut(run_id) else {
        return;
      };
      let Some(device) = entry
        .run
        .devices
        .iter_mut()
        .find(|d| d.device_id == device_id)
      else {
        return;
      };
      if device.state != PlayState::Playing {
        return;
      }
      change(device);
      let device = device.clone();
      event(&entry.run, device)
    };
    listener(&sent);
  }

  fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
    self.inner.lock().unwrap_or_else(|e| e.into_inner())
  }
}

fn apply(device: &mut DeviceRun, at: Progress) {
  device.loop_index = at.loop_index;
  device.step_index = at.step_index;
}

fn finish(device: &mut DeviceRun, end: &End) {
  match end {
    End::Done { .. } => {
      device.state = PlayState::Done;
      device.step_index = device.step_count.saturating_sub(1);
    }
    End::Stopped => device.state = PlayState::Stopped,
    End::Failed {
      step_index,
      message,
    } => {
      device.state = PlayState::Failed;
      device.step_index = *step_index;
      device.error = Some(format!("Step {}: {message}", step_index + 1));
    }
  }
}

fn event(run: &Run, device: DeviceRun) -> DeviceEvent {
  DeviceEvent {
    run_id: run.id.clone(),
    macro_id: run.macro_id.clone(),
    macro_name: run.macro_name.clone(),
    device,
  }
}

/// Drop the oldest finished runs past [`KEEP_FINISHED`].
fn prune(inner: &mut Inner) {
  let mut finished: Vec<(u64, String)> = inner
    .runs
    .values()
    .filter(|entry| !entry.run.active())
    .map(|entry| (entry.serial, entry.run.id.clone()))
    .collect();
  if finished.len() <= KEEP_FINISHED {
    return;
  }
  finished.sort_unstable();
  let excess = finished.len() - KEEP_FINISHED;
  for (_, id) in finished.into_iter().take(excess) {
    inner.runs.remove(&id);
  }
}

/// The process-wide run registry.
pub fn runs() -> &'static Runs {
  static RUNS: OnceLock<Runs> = OnceLock::new();
  RUNS.get_or_init(Runs::default)
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::macros::model::{Action, Repeat, Step};
  use futures_util::future::BoxFuture;
  use std::time::Duration;

  struct Quiet;

  impl Target for Quiet {
    fn perform<'a>(&'a self, _: &'a Action) -> BoxFuture<'a, Result<(), String>> {
      Box::pin(async { Ok(()) })
    }
    fn alive(&self) -> BoxFuture<'_, Result<(), String>> {
      Box::pin(async { Ok(()) })
    }
  }

  fn item(steps: usize) -> Macro {
    Macro {
      id: "m1".into(),
      name: "Farm".into(),
      steps: (0..steps)
        .map(|_| Step {
          delay_ms: 100,
          action: Action::Tap { x: 0.5, y: 0.5 },
        })
        .collect(),
      shortcut: None,
      created_at: "t".into(),
      updated_at: "t".into(),
    }
  }

  fn registry() -> &'static Runs {
    Box::leak(Box::new(Runs::default()))
  }

  fn heard() -> (Listener, Arc<Mutex<Vec<DeviceEvent>>>) {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let sink = Arc::clone(&seen);
    (
      Arc::new(move |event: &DeviceEvent| sink.lock().unwrap().push(event.clone())),
      seen,
    )
  }

  fn ids(names: &[&str]) -> Vec<String> {
    names.iter().map(|s| s.to_string()).collect()
  }

  #[tokio::test(start_paused = true)]
  async fn each_device_plays_and_one_can_stop_alone() {
    let runs = registry();
    let (listener, seen) = heard();
    let options = PlayOptions {
      repeat: Repeat::Forever,
      ..PlayOptions::default()
    };
    let run = runs
      .start(
        &item(2),
        &ids(&["a", "b", "a"]),
        options,
        "now".into(),
        |_| Arc::new(Quiet),
        listener,
      )
      .expect("start");
    assert_eq!(run.devices.len(), 2, "a device is named once");

    tokio::time::sleep(Duration::from_millis(350)).await;
    let a = runs.get(&run.id).unwrap().devices[0].clone();
    assert_eq!((a.loop_index, a.step_index), (1, 0));

    assert_eq!(runs.stop(None, &ids(&["a"])), 1);
    tokio::time::sleep(Duration::from_millis(10)).await;
    let now = runs.get(&run.id).unwrap();
    assert_eq!(now.devices[0].state, PlayState::Stopped);
    assert_eq!(now.devices[1].state, PlayState::Playing);
    assert!(now.active());

    assert_eq!(runs.stop(Some(&run.id), &[]), 1);
    tokio::time::sleep(Duration::from_millis(10)).await;
    assert!(!runs.get(&run.id).unwrap().active());
    assert!(seen.lock().unwrap().len() > 4);
  }

  #[tokio::test(start_paused = true)]
  async fn a_device_plays_one_macro_at_a_time() {
    let runs = registry();
    let (listener, _) = heard();
    runs
      .start(
        &item(1),
        &ids(&["a"]),
        PlayOptions::default(),
        "now".into(),
        |_| Arc::new(Quiet),
        Arc::clone(&listener),
      )
      .expect("start");
    let again = runs.start(
      &item(1),
      &ids(&["a"]),
      PlayOptions::default(),
      "now".into(),
      |_| Arc::new(Quiet),
      Arc::clone(&listener),
    );
    assert!(again.unwrap_err().contains("already plays"));
    assert!(
      runs
        .start(
          &item(0),
          &ids(&["b"]),
          PlayOptions::default(),
          "now".into(),
          |_| Arc::new(Quiet),
          listener
        )
        .is_err()
    );

    tokio::time::sleep(Duration::from_millis(200)).await;
    let done = &runs.list()[0].devices[0];
    assert_eq!(done.state, PlayState::Done);
  }
}
