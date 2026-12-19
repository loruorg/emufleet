//! Stopping everything a device owns, in one place.
//!
//! Eleven subsystems attach something long-lived to a running device: a pooled
//! console socket, a followed `adb logcat`, a bug report being pulled, a screen
//! recording, a frame stream feeding a tile, a GPS route being played, a
//! remembered radio state, a route gateway. Each of them outlives its device unless somebody
//! tells it not to, and each one failing to be told is its own bug: a leaked
//! `adb logcat` child holds a transport open on the adb server forever, and a
//! pooled socket for a dead emulator can be adopted under a **recycled console
//! port**, which is a write aimed at the wrong device rather than merely a
//! leak.
//!
//! The obvious shape — a call to each subsystem at each of the six lifecycle
//! points — is what this module exists to avoid. Six sites times eleven
//! subsystems is sixty-six chances to forget one, and a twelfth subsystem
//! lands with no single place that says what "stop a device" means. So there
//! are exactly two entry points here, [`for_device`] and [`everything`], and
//! every lifecycle point calls one of them:
//!
//! | Lifecycle point | Calls |
//! |---|---|
//! | [`crate::lifecycle::stop`], for every device stop (button, batch, fan-out) | [`for_device`] |
//! | [`crate::lifecycle::stop`], for each read-only fan-out instance | [`for_instance`] |
//! | `supervisor::apply`, when an emulator exits or goes away | [`for_device`] |
//! | `watcher`, when a read-only instance exits | [`for_instance`] |
//! | [`crate::lifecycle::quit`], at quit and at exit | [`everything`] |
//!
//! That table is the list to copy from. Every command that stops an emulator
//! goes through [`crate::lifecycle::stop`], so there is one place to add to.
//!
//! **Every function called from here is idempotent**, and every one of them
//! answers "nothing was running" rather than failing. That is what lets the
//! lifecycle points call this without first working out whether the device ever
//! started a stream, and what makes a double call — a stop racing a crash
//! detection, which happens constantly — harmless.
//!
//! Ordering inside [`for_device`] is deliberate: the things that spawn host
//! child processes go first, because those are what actually leak, and the
//! in-memory registries afterwards, because forgetting one costs nothing but a
//! stale entry.

use crate::adb::serial::Serial;

/// What [`for_device`] stopped, for a log line.
///
/// Counts rather than booleans because "stopped 3 streams" is the useful thing
/// to see in a log when a device that should have had one turns out to have
/// had three.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Stopped {
  /// Followed `adb logcat` sessions.
  pub logcat: usize,
  /// Bug reports whose host-side wait was cancelled.
  pub bug_reports: usize,
  /// Screen recordings.
  pub recordings: usize,
  /// Frame streams feeding a live tile.
  pub tiles: usize,
  /// Raw `adb::stream` children not owned by a logcat session.
  pub adb_streams: usize,
  /// GPS routes that were playing.
  pub routes: usize,
  /// Route gateways closed. A device's gateway closes with its last
  /// instance.
  pub gateways: usize,
}

impl Stopped {
  /// True when nothing was running, so a caller can skip its log line.
  pub fn is_empty(&self) -> bool {
    *self == Self::default()
  }
}

impl std::fmt::Display for Stopped {
  fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    write!(
      f,
      "{} logcat, {} bug report(s), {} recording(s), {} tile(s), {} adb stream(s), {} route(s), \
       {} gateway(s)",
      self.logcat,
      self.bug_reports,
      self.recordings,
      self.tiles,
      self.adb_streams,
      self.routes,
      self.gateways
    )
  }
}

/// Stop everything attached to one device.
///
/// `instance_id` keys the console pool and the remembered radio state;
/// `device_id` keys everything the UI addresses by device; `console_port` is
/// what the adb stream registry needs, because a raw stream is keyed by the
/// serial it was started against. A `console_port` of 0 means the record was
/// already cleared, so there is no serial to build and that one step is
/// skipped — which is correct, not a gap: a device with no port has no
/// transport for a stream to be holding.
///
/// Safe to call for a device that never started anything, and safe to call
/// twice.
///
/// # This blocks, so an async caller has to hand it to a blocking worker
///
/// Not a courtesy: [`crate::logs::logcat::stop`] kills the `adb logcat` child,
/// waits on it, joins its pipe-reader thread, and then joins the ticker thread
/// — which is asleep in `thread::sleep(emit_interval)`, 250 ms by default. That
/// is hundreds of milliseconds of `JoinHandle::join` per device, none of it
/// async. Run inline from an `async fn` it blocks a runtime worker, and in the
/// watcher's case it does so while the tick lock is held and before any status
/// event goes out. Every async caller therefore wraps this in
/// `tauri::async_runtime::spawn_blocking` and **awaits it** — awaits, because
/// the order is the whole point: nothing may still be writing when the console
/// port goes back to the pool.
pub fn for_device(device_id: &str, instance_id: &str, console_port: u16) -> Stopped {
  // Host child processes first. These are the ones that genuinely outlive the
  // app if nothing kills them.
  let logcat = usize::from(crate::logs::logcat::stop(device_id));
  let bug_reports = usize::from(crate::logs::bugreport::cancel(device_id));
  let recordings = crate::capture::record::stop_for_device(device_id);
  let tiles = crate::stream::frames::streams().stop_device(device_id);
  let adb_streams = match console_port {
    0 => 0,
    port => crate::adb::stream::registry().stop_for_serial(&Serial::for_console_port(port)),
  };

  // A route still playing would keep writing `geo fix` at a console port that
  // has just gone back to the pool and may already belong to a different
  // emulator. That is a wrong-device write, not a leak. Playback stops; the
  // loaded route and the last position stay, so the next start can use them.
  let routes = usize::from(
    crate::widgets::geo::state()
      .players()
      .stop(device_id)
      .is_ok(),
  );

  // The device's route gateway. It closes every connection it carried, so a
  // recycled port cannot reach the old route. Siblings of a fan-out share it,
  // so it closes with the last instance.
  let gateways = usize::from(crate::egress::release_instance(device_id, instance_id));

  // In-memory only from here down.
  //
  // The pooled socket has to go or the pool holds a connection to a dead
  // emulator, and a recycled console port can be adopted under a stale instance
  // id.
  crate::console::pool().forget(instance_id);
  // The guest's radio goes back to whatever its image boots with, so a
  // remembered signal strength or phone number would be a lie the moment it
  // starts again.
  crate::widgets::radio::forget(instance_id);
  crate::widgets::network::forget(instance_id);
  // A pause and a background priority belong to the run that ended.
  crate::vmstate::forget(device_id);
  crate::eco::forget(device_id);

  Stopped {
    logcat,
    bug_reports,
    recordings,
    tiles,
    adb_streams,
    routes,
    gateways,
  }
}

/// Stop what one read-only fan-out instance owns.
///
/// Only the parts keyed by the instance or its serial: its adb streams, its
/// share of the route gateway, its console socket and its radio state. The
/// logcat, recordings, tiles and route of the device belong to the device's
/// own instance, and a sibling that stops must not take them with it.
pub fn for_instance(device_id: &str, instance_id: &str, console_port: u16) -> Stopped {
  let adb_streams = match console_port {
    0 => 0,
    port => crate::adb::stream::registry().stop_for_serial(&Serial::for_console_port(port)),
  };
  let gateways = usize::from(crate::egress::release_instance(device_id, instance_id));
  crate::console::pool().forget(instance_id);
  crate::widgets::radio::forget(instance_id);
  crate::widgets::network::forget(instance_id);
  Stopped {
    adb_streams,
    gateways,
    ..Stopped::default()
  }
}

/// Stop everything this process started, for app exit.
///
/// Not a loop over [`for_device`]: at exit the authority on what is running is
/// each registry, not the device catalog. A stream whose device record was
/// already cleared — by a crash, by a reconcile, by a delete — is exactly the
/// one that would be missed by iterating devices, and exactly the one that
/// leaks.
pub fn everything() -> Stopped {
  let (logcat, bug_reports) = crate::commands::logs::shutdown_all();
  let stopped = Stopped {
    logcat,
    bug_reports,
    recordings: crate::capture::record::stop_all(),
    tiles: crate::stream::frames::streams().stop_all(),
    adb_streams: crate::adb::stream::registry().stop_all(),
    routes: crate::widgets::geo::state().forget_all(),
    gateways: crate::egress::release_all(),
  };
  // Batches are cancelled rather than counted: a batch is not a host process,
  // it is a loop that would otherwise keep starting emulators while the app is
  // going away.
  crate::fleet::batch::cancel_all();
  crate::console::pool().forget_all();
  stopped
}

#[cfg(test)]
mod tests {
  use super::*;

  /// The whole point of this module is that a lifecycle point can call it
  /// without first working out whether the device ever started anything.
  #[test]
  fn stopping_a_device_that_started_nothing_is_a_no_op() {
    let stopped = for_device("no-such-device", "no-such-instance", 0);
    assert!(stopped.is_empty(), "{stopped}");
  }

  /// A stop racing a crash detection is normal, so the second call must be as
  /// harmless as the first.
  #[test]
  fn stopping_the_same_device_twice_is_harmless() {
    let first = for_device("twice", "twice-instance", 5554);
    let second = for_device("twice", "twice-instance", 5554);
    assert!(first.is_empty(), "{first}");
    assert!(second.is_empty(), "{second}");
  }

  /// A cleared record has no port, and building `emulator-0` from it would aim
  /// a lookup at a serial no device ever has.
  #[test]
  fn a_cleared_port_skips_the_serial_step_rather_than_building_emulator_zero() {
    let stopped = for_device("cleared", "cleared-instance", 0);
    assert_eq!(stopped.adb_streams, 0);
  }

  /// [`for_device`] blocks: it kills the `adb logcat` child, joins its
  /// pipe-reader thread, and joins a ticker asleep for up to one emit interval
  /// (250 ms by default). Run inline from an `async fn` that stalls a runtime
  /// worker, and on the watcher's path it did so with the tick lock held and
  /// before a single status event went out. Every async entry point has to
  /// hand it to a blocking worker.
  ///
  /// Checked where it is written rather than by timing a call: nothing this
  /// crate can build (no `AppHandle`, no `State`) lets a test invoke those
  /// paths.
  #[test]
  fn every_async_entry_point_runs_the_teardown_on_a_blocking_worker() {
    let stop = include_str!("../lifecycle/stop.rs");
    for call in ["teardown::for_device(", "teardown::for_instance("] {
      let mut async_calls = 0;
      for (at, _) in stop.match_indices(call) {
        // Only an `async fn` runs on the runtime; a plain `fn` here is called
        // from a blocking worker already.
        let enclosing = stop[..at].rfind("fn ").expect("inside a function");
        if !stop[..enclosing].ends_with("async ") {
          continue;
        }
        async_calls += 1;
        let lead_in = &stop[at.saturating_sub(160)..at];
        assert!(
          lead_in.contains("spawn_blocking(move ||"),
          "lifecycle/stop.rs calls {call} inline on the runtime; it has to go to a blocking \
           worker"
        );
      }
      assert_eq!(
        async_calls, 1,
        "lifecycle/stop.rs should call {call} in one async place"
      );
    }
    // The commands stop through `lifecycle::stop` and never on their own.
    for (name, source) in [
      ("commands/device.rs", include_str!("../commands/device.rs")),
      ("commands/fleet.rs", include_str!("../commands/fleet.rs")),
      ("fleet/batch.rs", include_str!("../fleet/batch.rs")),
    ] {
      assert!(
        !source.contains("teardown::for_device(") && !source.contains("emulator.stop("),
        "{name} stops an emulator without lifecycle::stop"
      );
    }

    // The watcher reaches it through `supervisor::apply`, and the teardown has
    // to finish before `settle_one` hands the console port back to the pool,
    // so what moves is the whole synchronous settle step.
    let watcher = include_str!("watcher.rs");
    for call in [
      "spawn_blocking(move || settle(&app, observed))",
      "spawn_blocking(move || settle_exits(&app, &exited))",
      "spawn_blocking(move || settle_without_sdk(&handle, &pending))",
    ] {
      assert!(
        watcher.contains(call),
        "the watcher must settle on a blocking worker: {call}"
      );
    }
  }

  /// C9: a stop used to drop the loaded route and the last position. Both
  /// stay for the next start; only the playback stops.
  #[test]
  fn a_stop_keeps_the_last_position() {
    use crate::widgets::geo::{Fix, FixSource, LastFix};
    let device_id = "teardown-keeps-the-pin";
    crate::widgets::geo::state().remember(
      device_id,
      LastFix {
        fix: Fix {
          latitude: 51.5072,
          longitude: -0.1276,
          altitude: None,
          satellites: None,
          speed_knots: None,
        },
        bearing_degrees: None,
        source: FixSource::Manual,
        sent_at: chrono::Utc::now(),
      },
    );
    for_device(device_id, "teardown-keeps-the-pin-instance", 0);
    assert!(
      crate::widgets::geo::state().last_fix(device_id).is_some(),
      "the last position must survive a stop"
    );
    crate::widgets::geo::state().forget(device_id);
  }

  #[test]
  fn an_empty_result_reports_itself_as_empty() {
    assert!(Stopped::default().is_empty());
    let one = Stopped {
      tiles: 1,
      ..Stopped::default()
    };
    assert!(!one.is_empty());
  }
}
