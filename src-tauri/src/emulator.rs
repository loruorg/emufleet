//! Launching, probing and stopping emulator processes.

use crate::runtime::port_pool::{self, PortPair, PortPool};
use crate::runtime::{adb_server, output, proc};
use crate::sdk;
use std::collections::HashMap;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::Mutex;
use std::time::Duration;

/// Deadline for a single `adb` question. `adb` blocks indefinitely when its
/// server is wedged, and the watcher asks one each second for every booting
/// device; unbounded, one stuck transport froze the whole poll.
const ADB_PROBE_TIMEOUT: Duration = Duration::from_secs(8);
/// How long a guest may take to answer before its stop.
const ANSWER_TIMEOUT: Duration = Duration::from_secs(5);
/// Deadline for `emu kill`, which has to reach the console and be acknowledged.
const ADB_KILL_TIMEOUT: Duration = Duration::from_secs(15);
/// Deadlines for a console identity question during a port scan, one for each
/// try. The first is short, so a busy port that is not an emulator console
/// does not stall startup; the later ones give a loaded emulator time.
const CONSOLE_IDENTITY_TRIES: [Duration; 3] = [
  Duration::from_secs(4),
  Duration::from_secs(8),
  Duration::from_secs(12),
];
/// Deadline for the console kill sent while the app is quitting.
pub const SHUTDOWN_KILL_TIMEOUT: Duration = Duration::from_secs(4);
/// How long a stopped emulator may take to save its state and exit before it
/// is killed. The console `kill` makes it write the Quick Boot snapshot, and a
/// kill before that write ends loses the snapshot.
pub const STOP_GRACE: Duration = Duration::from_secs(30);

#[derive(Debug, Clone, serde::Serialize, PartialEq, Eq)]
pub struct EmulatorBootStatus {
  pub serial: String,
  /// adb sees the device, but the guest has not accepted the host key. Only
  /// ever true while `transport_online` is false.
  pub unauthorized: bool,
  pub transport_online: bool,
  pub system_boot_completed: bool,
  pub boot_animation_stopped: bool,
  pub package_manager_ready: bool,
}

impl EmulatorBootStatus {
  pub fn is_ready(&self) -> bool {
    !self.unauthorized
      && self.transport_online
      && self.system_boot_completed
      && self.boot_animation_stopped
      && self.package_manager_ready
  }

  /// Nothing answered on this serial.
  pub fn offline(serial: String) -> Self {
    Self {
      serial,
      unauthorized: false,
      transport_online: false,
      system_boot_completed: false,
      boot_animation_stopped: false,
      package_manager_ready: false,
    }
  }

  /// Build a status from the four raw `adb` answers. Pure, so the barrier
  /// logic is testable without an emulator.
  ///
  /// A device whose transport is not `device` is reported as fully offline:
  /// the other three answers are meaningless while the transport is down, and
  /// reporting stale `true`s there would make the UI claim progress it does
  /// not have.
  pub fn from_probes(
    serial: String,
    state: Option<&str>,
    boot_completed: Option<&str>,
    boot_animation: Option<&str>,
    package_path: Option<&str>,
  ) -> Self {
    if state == Some("unauthorized") {
      return Self::unauthorized(serial);
    }
    if state != Some("device") {
      return Self::offline(serial);
    }
    Self {
      serial,
      unauthorized: false,
      transport_online: true,
      system_boot_completed: boot_completed == Some("1"),
      // `-no-boot-anim` on Android 15 and later keeps the service from ever
      // starting, so the property stays empty. An empty value means the
      // animation is not running.
      boot_animation_stopped: matches!(boot_animation, Some("stopped" | "")),
      package_manager_ready: package_path.is_some_and(|path| path.starts_with("package:")),
    }
  }

  /// adb sees the device but may not use it.
  pub fn unauthorized(serial: String) -> Self {
    Self {
      unauthorized: true,
      ..Self::offline(serial)
    }
  }

  /// Build a status from the transport the adb server reports and the reply
  /// of [`BOOT_PROBE_SCRIPT`]. Pure.
  pub fn from_transport(
    serial: String,
    transport: Option<&adb_server::Transport>,
    probe: Option<&str>,
  ) -> Self {
    let state = match transport {
      Some(adb_server::Transport::Device) => "device",
      Some(adb_server::Transport::Unauthorized) => "unauthorized",
      _ => return Self::offline(serial),
    };
    let reply = probe.map(parse_boot_probe).unwrap_or_default();
    Self::from_probes(
      serial,
      Some(state),
      reply.boot_completed.as_deref(),
      reply.boot_animation.as_deref(),
      reply.package_path.as_deref(),
    )
  }

  /// The first barrier that has not been crossed, for the UI to name. `None`
  /// once the device is ready.
  pub fn stalled_at(&self) -> Option<&'static str> {
    if self.unauthorized {
      Some("unauthorized")
    } else if !self.transport_online {
      Some("transport")
    } else if !self.system_boot_completed {
      Some("system_boot")
    } else if !self.boot_animation_stopped {
      Some("boot_animation")
    } else if !self.package_manager_ready {
      Some("package_manager")
    } else {
      None
    }
  }
}

/// Everything a launch needs.
#[derive(Debug, Clone, Copy)]
pub struct LaunchSpec<'a> {
  pub sdk_path: &'a Path,
  pub avd_name: &'a str,
  /// Unique per running instance. Becomes the emulator's `-id` and the key of
  /// [`EmulatorStore::processes`].
  pub instance_id: &'a str,
  pub headless: bool,
  /// What this launch does about snapshots, decided by
  /// [`crate::snapshot::LaunchPlan`] from the device's boot policy. It also
  /// owns `-wipe-data` and `-read-only`, because both of those force a cold
  /// boot and the plan is the one place that knows it.
  ///
  /// A reference so `LaunchSpec` stays `Copy`.
  pub boot: &'a crate::snapshot::LaunchPlan,
  /// Every other per-launch flag, appended last so it can never displace a
  /// fixed one. Three producers feed it, and a caller concatenates whichever
  /// apply:
  ///
  /// - [`crate::devsettings::launch_flags`] — `-timezone`, `-change-locale`,
  ///   `-writable-system`.
  /// - [`crate::nettools::record_launch`] — `-http-proxy`, `-dns-server`,
  ///   `-tcpdump`.
  /// - [`crate::fleet::instances::launch_args`] — `-wifi-mac-address`.
  pub extra_flags: &'a [String],
  /// Where the emulator's stdout and stderr go. See [`crate::runtime::output`].
  pub log_path: &'a Path,
}

/// The ports a launch took.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Launched {
  pub console_port: u16,
  pub adb_port: u16,
}

/// What `stop` actually did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StopOutcome {
  /// The console confirmed our AVD and was told to quit.
  Killed,
  /// Nothing answered on that port. Only our own child handle was cleaned up.
  NotRunning,
  /// Something else owns the port now. Nothing was killed.
  Foreign { found: String },
}

/// Who owns a console port.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Ownership {
  Ours,
  Foreign(String),
  /// The port answered nothing recognisable.
  Silent,
}

/// An emulator console found by a port scan.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LiveConsole {
  pub console_port: u16,
  pub avd_name: String,
}

pub struct EmulatorStore {
  /// Child handles keyed by **instance id**, not AVD name. Keying on the AVD
  /// name meant a second start of the same AVD silently overwrote the first
  /// handle, orphaning a live QEMU process that nothing could then stop.
  pub processes: Mutex<HashMap<String, Child>>,
  pub ports: PortPool,
}

impl Default for EmulatorStore {
  fn default() -> Self {
    Self {
      processes: Mutex::new(HashMap::new()),
      ports: PortPool::new(),
    }
  }
}

impl EmulatorStore {
  pub fn new() -> Self {
    Self::default()
  }

  /// True when this process is holding a child handle for that instance.
  pub fn is_running_instance(&self, instance_id: &str) -> bool {
    self
      .processes
      .lock()
      .map(|procs| procs.contains_key(instance_id))
      .unwrap_or(false)
  }

  /// Launch an emulator on a probed, reclaimable console/adb port pair.
  ///
  /// Refuses when a child handle for the same instance is already held: the
  /// old code inserted over it, which lost the only handle to a running QEMU.
  pub fn start(&self, spec: LaunchSpec<'_>) -> Result<Launched, String> {
    // The guest trusts the `adbkey.pub` the emulator finds at boot. Normally
    // `commands::setup` made the pair long before this, off the async
    // runtime, so this is two `stat` calls.
    if let Err(error) = crate::adb::ensure_host_key(spec.sdk_path) {
      log::warn!(
        "no managed adb key before booting {}: {error}",
        spec.avd_name
      );
    }
    self.start_with(spec, |spec, console, adb| {
      self.spawn_emulator(spec, console, adb)
    })
  }

  /// [`start`](Self::start) with the spawn injected, so the claim can be tested
  /// without a real emulator binary.
  ///
  /// The whole body is ONE critical section on `processes`. Checking for a
  /// vacancy, releasing the lock, acquiring a port and spawning was a
  /// check-then-act: two starts of the same device both saw the slot free, both
  /// spawned a QEMU, and the second `insert` returned the first `Child` — which
  /// was dropped, and `Child::drop` neither kills nor waits. That left a live
  /// emulator holding a console port and the AVD's `multiinstance.lock` with
  /// nothing in the process able to reach it. Holding the guard across the
  /// spawn costs a few milliseconds of a start; nothing else takes this lock
  /// while holding the port pool, so the order cannot deadlock.
  fn start_with(
    &self,
    spec: LaunchSpec<'_>,
    spawn: impl FnOnce(LaunchSpec<'_>, u16, u16) -> Result<Child, String>,
  ) -> Result<Launched, String> {
    let mut procs = self
      .processes
      .lock()
      .map_err(|e| format!("process table lock: {e}"))?;
    if procs.contains_key(spec.instance_id) {
      return Err(format!(
        "{} is already running; stop it before starting it again",
        spec.avd_name
      ));
    }

    let PortPair { console, adb } = self.ports.acquire()?;
    match spawn(spec, console, adb) {
      Ok(child) => {
        procs.insert(spec.instance_id.to_string(), child);
        Ok(Launched {
          console_port: console,
          adb_port: adb,
        })
      }
      Err(e) => {
        // A port held by a launch that never happened is a port lost forever.
        self.ports.release(console);
        Err(e)
      }
    }
  }

  fn spawn_emulator(&self, spec: LaunchSpec<'_>, console: u16, adb: u16) -> Result<Child, String> {
    // `ANDROID_AVD_HOME`, the SDK root and the managed user directory come
    // from `proc::hidden_command`, the same for this spawn as for every adb
    // call, so the emulator injects the key the adb server offers.
    let mut cmd = proc::hidden_command(sdk::get_emulator_path(spec.sdk_path));
    cmd.arg("-avd").arg(spec.avd_name);
    // `-ports <console>,<adb>` and `-id <name>` are both verified present in
    // this SDK's `emulator -help-all`. `-ports` pins both halves of the pair
    // the pool reserved; `-port` would only pin the console and let the
    // emulator pick the adb side, which the pool cannot then account for.
    cmd.arg("-ports").arg(format!("{console},{adb}"));
    // The gRPC port follows from the console port, so it is known only here.
    cmd.args(crate::grpc::launch_args(console));
    cmd.arg("-id").arg(spec.instance_id);
    if spec.headless {
      cmd.arg("-no-window");
    }
    cmd.arg("-no-boot-anim");
    // The extended window's own Location tab holds a position and re-sends it,
    // which fights a route played from `widgets::geo`. Verified present in this
    // SDK's `emulator -help-all`:
    //   -no-location-ui    Disable the location UI in the extended window.
    cmd.arg("-no-location-ui");
    // No usage statistics and no crash reports leave the host. Verified
    // present in this SDK's `emulator -help-all`:
    //   -no-metrics                  Disable metrics reporting.
    //   -crash-report-mode disabled  Override crash reporting mode.
    cmd.arg("-no-metrics");
    cmd.args(["-crash-report-mode", "disabled"]);
    // Was a hard-coded `-no-snapshot-save` / `-no-snapshot-load` pair, which
    // made every start a full cold boot. The device's boot policy decides now,
    // and produces exactly that pair for `ColdBoot`, which is what a device
    // with no stored policy still gets.
    cmd.args(spec.boot.args());
    // `-gpu` and `-accel`, decided per host by `hostcheck` rather than left to
    // the emulator's own `auto`.
    //
    // `auto` defers to whatever `hw.gpu.mode` was frozen into the AVD at
    // creation time (`emulator -help-gpu` says so outright), which is how an
    // AVD ends up silently pinned to a software rasteriser. The previous
    // `-accel on` was worse than nothing: `emulator -help-accel` states that
    // `on` makes the emulator *refuse to start* when KVM/WHPX/AEHD is not
    // usable, so a Linux box with an unopenable `/dev/kvm` could not launch at
    // all. `hostcheck::ACCEL_MODE` is `auto` on every platform.
    cmd.args(crate::hostcheck::launch_flags(spec.headless));
    // Per-device settings, network settings and fan-out flags. Last, so a
    // stored value can never displace one of the fixed flags above.
    cmd.args(spec.extra_flags);

    // Both streams into the device's log, so an emulator that exits at once
    // leaves its reason where the watcher can read it. A log that cannot be
    // opened does not stop the launch.
    cmd.stdin(Stdio::null());
    match output::open_for_launch(spec.log_path).and_then(|file| Ok((file.try_clone()?, file))) {
      Ok((out, err)) => {
        cmd.stdout(out).stderr(err);
      }
      Err(error) => {
        log::warn!(
          "no emulator log for {} at {}: {error}",
          spec.avd_name,
          spec.log_path.display()
        );
        cmd.stdout(Stdio::null()).stderr(Stdio::null());
      }
    }

    cmd
      .spawn()
      .map_err(|e| format!("Failed to start emulator: {e}"))
  }

  /// Stop an instance, refusing to kill a console that is not ours.
  ///
  /// The old code fired `adb -s emulator-<port> emu kill` at whatever port the
  /// record happened to hold. A stale port that some other emulator has since
  /// taken meant killing a stranger's session.
  ///
  /// Async because the identity check and the kill are two `adb` round trips
  /// worth up to twenty seconds between them; run on the shared runtime thread
  /// they would stall every other command.
  pub async fn stop(
    &self,
    sdk_path: &Path,
    instance_id: &str,
    console_port: u16,
    expected_avd: &str,
  ) -> StopOutcome {
    let outcome = if console_port == 0 {
      StopOutcome::NotRunning
    } else {
      let reported = console_avd_name_async(sdk_path, console_port).await;
      match ownership(expected_avd, reported.as_deref()) {
        Ownership::Ours => {
          console_kill_async(sdk_path, console_port, ADB_KILL_TIMEOUT).await;
          // The emulator saves its Quick Boot state after it answers the
          // kill. Wait for it to exit; a kill before that loses the save.
          self
            .wait_for_exit(instance_id, console_port, STOP_GRACE)
            .await;
          StopOutcome::Killed
        }
        Ownership::Foreign(found) => StopOutcome::Foreign { found },
        Ownership::Silent => StopOutcome::NotRunning,
      }
    };

    // Our own child is cleaned up whatever the console said: if the port now
    // belongs to somebody else, the process we are holding is not where the
    // record claims, and killing our own handle is still right. Reaped off the
    // runtime: the wait lasts as long as QEMU takes to unmap its guest RAM.
    self.kill_instance_async(instance_id).await;

    // The port goes back to the pool even when it turned out to be a
    // stranger's: we do not own it, so holding a reservation for it only
    // wastes a slot. Nothing can collide, because every allocation binds the
    // pair first and skips anything already listening.
    self.ports.release(console_port);
    outcome
  }

  /// Wait until an emulator that was told to quit has gone, up to `grace`.
  ///
  /// With a child handle, the handle says when the process exits. Without one
  /// (an emulator adopted at launch) the console port closing is the sign.
  /// Returns whether it went within the time.
  pub async fn wait_for_exit(&self, instance_id: &str, console_port: u16, grace: Duration) -> bool {
    let deadline = tokio::time::Instant::now() + grace;
    loop {
      let gone = match self.child_exited(instance_id) {
        Some(exited) => exited,
        None => port_pool::tcp_port_free(console_port),
      };
      if gone {
        return true;
      }
      if tokio::time::Instant::now() >= deadline {
        log::warn!("the emulator on {console_port} did not exit within {grace:?}");
        return false;
      }
      tokio::time::sleep(EXIT_POLL).await;
    }
  }

  /// `Some(true)` when the held child has exited, `Some(false)` while it runs,
  /// `None` when no handle is held.
  pub fn child_exited(&self, instance_id: &str) -> Option<bool> {
    let mut procs = self.processes.lock().ok()?;
    let child = procs.get_mut(instance_id)?;
    Some(!matches!(child.try_wait(), Ok(None)))
  }

  /// Remove a child handle, killing and reaping the process if it is still up.
  /// Returns whether a handle was held.
  ///
  /// `kill_and_reap` *waits* for the process, and a QEMU with gigabytes of
  /// guest RAM takes a noticeable time to exit after `SIGKILL`. On the async
  /// runtime that wait stalled every other command, so the handle is taken
  /// under the lock and the kill and the wait run on the blocking pool. The
  /// call still returns only once the process is gone: a start that follows
  /// needs the AVD's `multiinstance.lock` released.
  pub async fn kill_instance_async(&self, instance_id: &str) -> bool {
    let Some(mut child) = self.take_instance(instance_id) else {
      return false;
    };
    let reaped =
      tauri::async_runtime::spawn_blocking(move || proc::kill_and_reap(&mut child)).await;
    if let Err(error) = reaped {
      log::warn!("reaping the emulator for {instance_id} failed: {error}");
    }
    true
  }

  /// Remove a child handle from the table without touching the process.
  fn take_instance(&self, instance_id: &str) -> Option<Child> {
    self
      .processes
      .lock()
      .ok()
      .and_then(|mut procs| procs.remove(instance_id))
  }

  /// Reap every child that has exited on its own, with its exit code. Without
  /// this each start/stop cycle leaked a zombie PID.
  pub fn reap_finished(&self) -> Vec<Exited> {
    let Ok(mut procs) = self.processes.lock() else {
      return Vec::new();
    };
    let finished: Vec<Exited> = procs
      .iter_mut()
      .filter_map(|(id, child)| match child.try_wait() {
        // `try_wait` reaps as a side effect once it reports an exit status.
        Ok(Some(status)) => Some(Exited {
          instance_id: id.clone(),
          code: status.code(),
        }),
        Ok(None) => None,
        // The handle is unusable; drop it rather than poll it forever.
        Err(_) => Some(Exited {
          instance_id: id.clone(),
          code: None,
        }),
      })
      .collect();
    for exited in &finished {
      procs.remove(&exited.instance_id);
    }
    finished
  }

  /// Quit every emulator this session owns, gracefully first.
  ///
  /// The console kill goes only to ports the pool is holding, which is itself
  /// the ownership proof: the pool only ever holds a port this process bound
  /// for its own launch or adopted after the console confirmed our AVD name.
  /// No identity round trip is made here — the user is waiting for the window
  /// to close.
  pub fn shutdown(&self, sdk_path: Option<&Path>) -> usize {
    if let Some(sdk) = sdk_path {
      for console in self.ports.taken_ports() {
        console_kill(sdk, console, SHUTDOWN_KILL_TIMEOUT);
      }
    }
    let killed = self.kill_all();
    self.ports.retain(&[]);
    killed
  }

  /// Quit every emulator this session owns and give each the time to save
  /// before it is killed. All of them quit at the same time. For the quit
  /// flow, which runs on the async runtime before the process exits.
  pub async fn shutdown_gracefully(&self, sdk_path: &Path, grace: Duration) -> usize {
    let consoles = self.ports.taken_ports();
    futures_util::future::join_all(
      consoles
        .iter()
        .map(|console| console_kill_async(sdk_path, *console, SHUTDOWN_KILL_TIMEOUT)),
    )
    .await;
    let deadline = tokio::time::Instant::now() + grace;
    while tokio::time::Instant::now() < deadline {
      let children_left = self
        .processes
        .lock()
        .map(|mut procs| {
          procs
            .values_mut()
            .any(|child| matches!(child.try_wait(), Ok(None)))
        })
        .unwrap_or(false);
      let consoles_left = consoles
        .iter()
        .any(|console| !port_pool::tcp_port_free(*console));
      if !children_left && !consoles_left {
        break;
      }
      tokio::time::sleep(EXIT_POLL).await;
    }
    let killed = tauri::async_runtime::spawn_blocking({
      let children: Vec<Child> = match self.processes.lock() {
        Ok(mut procs) => procs.drain().map(|(_, child)| child).collect(),
        Err(_) => Vec::new(),
      };
      move || {
        let count = children.len();
        for mut child in children {
          proc::kill_and_reap(&mut child);
        }
        count
      }
    })
    .await
    .unwrap_or(0);
    self.ports.retain(&[]);
    killed
  }

  /// Kill and reap every child this process owns. For the exit handler: on
  /// Unix an un-killed QEMU is reparented to init and keeps both its console
  /// port and its `multiinstance.lock`; on Windows there is no Job Object here,
  /// so it survives too.
  pub fn kill_all(&self) -> usize {
    // Drained under the lock, killed and reaped after it is released, so a
    // `start` or `is_running_instance` on another thread never waits behind
    // a whole fleet of exiting QEMU processes.
    let children: Vec<Child> = match self.processes.lock() {
      Ok(mut procs) => procs.drain().map(|(_, child)| child).collect(),
      Err(_) => return 0,
    };
    let count = children.len();
    for mut child in children {
      proc::kill_and_reap(&mut child);
    }
    count
  }

  /// Blocking readiness check. Kept synchronous because the fingerprint
  /// commands call it from blocking command bodies.
  pub fn is_alive(sdk_path: &Path, port: u16) -> bool {
    Self::boot_status(sdk_path, port).is_ready()
  }

  /// Blocking boot probe.
  pub fn boot_status(sdk_path: &Path, port: u16) -> EmulatorBootStatus {
    let serial = port_pool::serial_for(port);
    let state = adb_stdout(sdk_path, &serial, &["get-state"]);
    if state.as_deref() != Some("device") {
      return EmulatorBootStatus::offline(serial);
    }
    let boot_completed = adb_stdout(sdk_path, &serial, BOOT_COMPLETED_ARGS);
    let boot_animation = adb_stdout(sdk_path, &serial, BOOT_ANIMATION_ARGS);
    let package_manager = adb_stdout(sdk_path, &serial, PACKAGE_MANAGER_ARGS);
    EmulatorBootStatus::from_probes(
      serial,
      state.as_deref(),
      boot_completed.as_deref(),
      boot_animation.as_deref(),
      package_manager.as_deref(),
    )
  }

  /// Boot probe that never blocks the caller's thread. The transport comes
  /// from the adb server socket; the three guest questions go in one `adb
  /// shell`, so a probe is one process.
  pub async fn boot_status_async(sdk_path: &Path, port: u16) -> EmulatorBootStatus {
    let serial = port_pool::serial_for(port);
    let transports = adb_server::transports().await;
    let transport = transports.as_ref().and_then(|all| all.get(&serial));
    Self::boot_status_on(sdk_path, serial.clone(), transport).await
  }

  /// [`Self::boot_status_async`] for a caller that already has the
  /// transport list. Asks the guest only when the transport is `device`.
  pub async fn boot_status_on(
    sdk_path: &Path,
    serial: String,
    transport: Option<&adb_server::Transport>,
  ) -> EmulatorBootStatus {
    let probe = match transport {
      Some(adb_server::Transport::Device) => {
        let mut cmd = adb_command(sdk_path, &serial);
        cmd.args(["shell", BOOT_PROBE_SCRIPT]);
        // The exit code is that of the last question, which fails while the
        // package manager is not up. The answers before it still count.
        proc::run_async(cmd, ADB_PROBE_TIMEOUT)
          .await
          .ok()
          .map(|output| output.stdout)
      }
      _ => None,
    };
    EmulatorBootStatus::from_transport(serial, transport, probe.as_deref())
  }
}

/// How often a stop checks whether the emulator has gone.
const EXIT_POLL: Duration = Duration::from_millis(250);

/// A child that exited on its own.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Exited {
  pub instance_id: String,
  /// `None` when a signal ended it.
  pub code: Option<i32>,
}

/// The three boot questions in one guest shell. Each answer is on its own
/// keyed line, so an empty value (`init.svc.bootanim` on Android 15 and later)
/// cannot shift the others.
pub const BOOT_PROBE_SCRIPT: &str = "echo b=$(getprop sys.boot_completed); \
   echo a=$(getprop init.svc.bootanim); echo p=$(cmd package path android 2>/dev/null)";

/// The answers of [`BOOT_PROBE_SCRIPT`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BootProbeReply {
  pub boot_completed: Option<String>,
  pub boot_animation: Option<String>,
  pub package_path: Option<String>,
}

/// Parse the keyed reply of [`BOOT_PROBE_SCRIPT`]. Pure. A missing key stays
/// `None`; a key with no value is an empty string.
pub fn parse_boot_probe(reply: &str) -> BootProbeReply {
  let mut parsed = BootProbeReply::default();
  for line in reply.lines() {
    let line = line.trim_end_matches('\r');
    let Some((key, value)) = line.split_once('=') else {
      continue;
    };
    let value = Some(value.trim().to_string());
    match key.trim() {
      "b" => parsed.boot_completed = value,
      "a" => parsed.boot_animation = value,
      "p" => parsed.package_path = value.filter(|text| !text.is_empty()),
      _ => {}
    }
  }
  parsed
}

const BOOT_COMPLETED_ARGS: &[&str] = &["shell", "getprop", "sys.boot_completed"];
const BOOT_ANIMATION_ARGS: &[&str] = &["shell", "getprop", "init.svc.bootanim"];
const PACKAGE_MANAGER_ARGS: &[&str] = &["shell", "cmd", "package", "path", "android"];

/// An `adb` invocation aimed at one serial, with no console window on Windows
/// and with the managed environment, which also widens the emulator scan range.
///
/// `ADB_LOCAL_TRANSPORT_MAX_PORT` is read by the adb *server* when it starts.
/// It only takes effect if this call is the one that starts the server, which
/// is why the port pool hands out the low ports first: those are visible to a
/// server that was already running with the stock 5585 bound.
fn adb_command(sdk_path: &Path, serial: &str) -> Command {
  let mut cmd = proc::hidden_command(sdk::get_adb_path(sdk_path));
  cmd.arg("-s").arg(serial);
  cmd
}

fn adb_stdout(sdk_path: &Path, serial: &str, args: &[&str]) -> Option<String> {
  let mut cmd = adb_command(sdk_path, serial);
  cmd.args(args);
  proc::stdout_of(cmd, ADB_PROBE_TIMEOUT)
}

/// True when the guest on a console port runs a command. The picture and the
/// console of an emulator go on when its guest stands still, so they say
/// nothing about it.
pub async fn answers(sdk_path: &Path, console_port: u16) -> bool {
  let mut cmd = adb_command(sdk_path, &port_pool::serial_for(console_port));
  cmd.args(["shell", "echo", "up"]);
  proc::stdout_of_async(cmd, ANSWER_TIMEOUT)
    .await
    .is_some_and(|reply| reply.trim() == "up")
}

/// Tell one console to quit, with an explicit deadline. `true` when `adb`
/// reported success; a `false` here is normal for a console that has already
/// gone away.
pub fn console_kill(sdk_path: &Path, console_port: u16, timeout: Duration) -> bool {
  let mut cmd = adb_command(sdk_path, &port_pool::serial_for(console_port));
  cmd.args(["emu", "kill"]);
  matches!(proc::run(cmd, timeout), Ok(output) if output.success)
}

/// Async twin of [`console_kill`]. The emulator saves its Quick Boot state
/// before it goes, so its folder lets go of it first.
pub async fn console_kill_async(sdk_path: &Path, console_port: u16, timeout: Duration) -> bool {
  crate::folder::end(console_port).await;
  let mut cmd = adb_command(sdk_path, &port_pool::serial_for(console_port));
  cmd.args(["emu", "kill"]);
  matches!(proc::run_async(cmd, timeout).await, Ok(output) if output.success)
}

/// Ask the emulator console which AVD it is running. This is the ownership
/// proof every kill is gated on.
pub async fn console_avd_name_async(sdk_path: &Path, console_port: u16) -> Option<String> {
  console_avd_name_with(sdk_path, console_port, CONSOLE_IDENTITY_TRIES[0]).await
}

async fn console_avd_name_with(
  sdk_path: &Path,
  console_port: u16,
  timeout: Duration,
) -> Option<String> {
  let mut cmd = adb_command(sdk_path, &port_pool::serial_for(console_port));
  cmd.args(["emu", "avd", "name"]);
  proc::stdout_of_async(cmd, timeout)
    .await
    .and_then(|out| parse_emu_avd_name(&out))
}

/// [`console_avd_name_async`] with more tries and longer deadlines, for the
/// launch scan. A loaded emulator can take more than one short deadline to
/// answer, and a record given up on after one try was released while its
/// emulator ran.
async fn console_avd_name_patient(sdk_path: &Path, console_port: u16) -> Option<String> {
  for timeout in CONSOLE_IDENTITY_TRIES {
    if port_pool::tcp_port_free(console_port) {
      return None;
    }
    if let Some(name) = console_avd_name_with(sdk_path, console_port, timeout).await {
      return Some(name);
    }
  }
  None
}

/// Pull the AVD name out of an `emu avd name` reply.
///
/// The console answers with the name on its own line followed by an `OK`
/// acknowledgement; a refused command answers `KO: ...`.
pub fn parse_emu_avd_name(stdout: &str) -> Option<String> {
  stdout
    .lines()
    .map(str::trim)
    .find(|line| !line.is_empty() && *line != "OK" && !line.starts_with("KO"))
    .map(str::to_string)
}

/// Compare two AVD names leniently.
///
/// The emulator is free to normalise the name it reports, so a strict equality
/// check risks refusing to stop a device we really do own. Case and the
/// `-`/`_` distinction are ignored; nothing else is.
pub fn avd_names_match(a: &str, b: &str) -> bool {
  fn normalize(value: &str) -> String {
    value
      .trim()
      .chars()
      .map(|c| match c {
        '-' => '_',
        other => other.to_ascii_lowercase(),
      })
      .collect()
  }
  !a.trim().is_empty() && normalize(a) == normalize(b)
}

/// Decide whether a console belongs to the device we are about to act on.
pub fn ownership(expected_avd: &str, reported: Option<&str>) -> Ownership {
  match reported {
    None => Ownership::Silent,
    Some(name) if avd_names_match(expected_avd, name) => Ownership::Ours,
    Some(name) => Ownership::Foreign(name.to_string()),
  }
}

/// Find every emulator console currently listening in the pool's range.
///
/// The TCP probe comes first and is cheap; `adb` is only asked about ports that
/// are actually busy, so a machine with no emulators running costs 65 failed
/// binds and not one subprocess. The identity questions that do get asked run
/// together, so an unrelated service squatting on one of these ports costs one
/// timeout rather than one each.
pub async fn scan_live_consoles(sdk_path: &Path) -> Vec<LiveConsole> {
  let busy: Vec<u16> = port_pool::console_ports()
    .filter(|port| !port_pool::tcp_port_free(*port))
    .collect();
  let named = futures_util::future::join_all(
    busy
      .iter()
      .map(|port| console_avd_name_patient(sdk_path, *port)),
  )
  .await;
  busy
    .into_iter()
    .zip(named)
    .filter_map(|(console_port, avd_name)| {
      avd_name.map(|avd_name| LiveConsole {
        console_port,
        avd_name,
      })
    })
    .collect()
}

#[cfg(test)]
mod tests {
  use super::{
    EmulatorBootStatus, EmulatorStore, LaunchSpec, Ownership, StopOutcome, avd_names_match,
    ownership, parse_emu_avd_name, proc,
  };

  fn status() -> EmulatorBootStatus {
    EmulatorBootStatus {
      serial: "emulator-5554".to_string(),
      unauthorized: false,
      transport_online: true,
      system_boot_completed: true,
      boot_animation_stopped: true,
      package_manager_ready: true,
    }
  }

  #[test]
  fn ready_requires_every_boot_barrier() {
    let ready = status();
    assert!(ready.is_ready());
    assert_eq!(ready.stalled_at(), None);

    for mutate in [
      |value: &mut EmulatorBootStatus| value.transport_online = false,
      |value: &mut EmulatorBootStatus| value.system_boot_completed = false,
      |value: &mut EmulatorBootStatus| value.boot_animation_stopped = false,
      |value: &mut EmulatorBootStatus| value.package_manager_ready = false,
    ] {
      let mut incomplete = ready.clone();
      mutate(&mut incomplete);
      assert!(!incomplete.is_ready());
      assert!(incomplete.stalled_at().is_some());
    }
  }

  #[test]
  fn stalled_at_names_the_first_unmet_barrier() {
    let mut probing = status();
    probing.transport_online = false;
    assert_eq!(probing.stalled_at(), Some("transport"));

    let mut booting = status();
    booting.system_boot_completed = false;
    assert_eq!(booting.stalled_at(), Some("system_boot"));

    let mut animating = status();
    animating.boot_animation_stopped = false;
    assert_eq!(animating.stalled_at(), Some("boot_animation"));

    let mut packaging = status();
    packaging.package_manager_ready = false;
    assert_eq!(packaging.stalled_at(), Some("package_manager"));
  }

  #[test]
  fn probes_build_the_expected_status() {
    let ready = EmulatorBootStatus::from_probes(
      "emulator-5554".to_string(),
      Some("device"),
      Some("1"),
      Some("stopped"),
      Some("package:/system/framework/framework-res.apk"),
    );
    assert!(ready.is_ready());

    let half = EmulatorBootStatus::from_probes(
      "emulator-5554".to_string(),
      Some("device"),
      Some("0"),
      Some("running"),
      None,
    );
    assert!(half.transport_online);
    assert!(!half.system_boot_completed);
    assert!(!half.boot_animation_stopped);
    assert!(!half.package_manager_ready);
  }

  #[test]
  fn an_offline_transport_reports_nothing_else_as_reached() {
    for state in [None, Some("offline"), Some("")] {
      let probed = EmulatorBootStatus::from_probes(
        "emulator-5554".to_string(),
        state,
        Some("1"),
        Some("stopped"),
        Some("package:x"),
      );
      assert_eq!(
        probed,
        EmulatorBootStatus::offline("emulator-5554".to_string()),
        "state {state:?} must not report later barriers as met"
      );
    }
  }

  #[test]
  fn a_boot_animation_that_never_started_counts_as_stopped() {
    let probed = EmulatorBootStatus::from_probes(
      "emulator-5554".to_string(),
      Some("device"),
      Some("1"),
      Some(""),
      Some("package:/system/framework/framework-res.apk"),
    );
    assert!(probed.is_ready());
  }

  #[test]
  fn an_unauthorized_transport_is_its_own_stall() {
    let probed = EmulatorBootStatus::from_probes(
      "emulator-5554".to_string(),
      Some("unauthorized"),
      None,
      None,
      None,
    );
    assert!(probed.unauthorized);
    assert!(!probed.transport_online);
    assert!(!probed.is_ready());
    assert_eq!(probed.stalled_at(), Some("unauthorized"));
  }

  #[test]
  fn the_keyed_boot_reply_keeps_an_empty_value_in_its_place() {
    let reply = super::parse_boot_probe("b=1\na=\np=package:/system/framework/framework-res.apk\n");
    assert_eq!(reply.boot_completed.as_deref(), Some("1"));
    assert_eq!(reply.boot_animation.as_deref(), Some(""));
    assert_eq!(
      reply.package_path.as_deref(),
      Some("package:/system/framework/framework-res.apk")
    );

    let early = super::parse_boot_probe("b=\r\na=running\r\np=\r\n");
    assert_eq!(early.boot_completed.as_deref(), Some(""));
    assert_eq!(early.boot_animation.as_deref(), Some("running"));
    assert_eq!(early.package_path, None);
  }

  /// Android 15 and later with `-no-boot-anim`: the property is empty, and
  /// the device is ready.
  #[test]
  fn a_ready_android_15_guest_passes_from_the_transport_path() {
    let ready = EmulatorBootStatus::from_transport(
      "emulator-5554".to_string(),
      Some(&crate::runtime::adb_server::Transport::Device),
      Some("b=1\na=\np=package:/system/framework/framework-res.apk\n"),
    );
    assert!(ready.is_ready(), "{ready:?}");

    let gone = EmulatorBootStatus::from_transport("emulator-5554".to_string(), None, None);
    assert_eq!(
      gone,
      EmulatorBootStatus::offline("emulator-5554".to_string())
    );

    let unauthorized = EmulatorBootStatus::from_transport(
      "emulator-5554".to_string(),
      Some(&crate::runtime::adb_server::Transport::Unauthorized),
      None,
    );
    assert_eq!(unauthorized.stalled_at(), Some("unauthorized"));
  }

  #[test]
  fn package_manager_readiness_needs_a_real_package_line() {
    let probed = EmulatorBootStatus::from_probes(
      "emulator-5554".to_string(),
      Some("device"),
      Some("1"),
      Some("stopped"),
      Some("Failure: no such package"),
    );
    assert!(!probed.package_manager_ready);
  }

  #[test]
  fn console_replies_are_parsed_down_to_the_name() {
    assert_eq!(
      parse_emu_avd_name("emufleet_abc\nOK\n").as_deref(),
      Some("emufleet_abc")
    );
    assert_eq!(
      parse_emu_avd_name("\r\nemufleet_abc\r\nOK\r\n").as_deref(),
      Some("emufleet_abc")
    );
    assert_eq!(parse_emu_avd_name("OK"), None);
    assert_eq!(parse_emu_avd_name("KO: unknown command"), None);
    assert_eq!(parse_emu_avd_name(""), None);
  }

  #[test]
  fn avd_name_comparison_ignores_case_and_dash_underscore() {
    assert!(avd_names_match("emufleet_abc", "emufleet_abc"));
    assert!(avd_names_match("emufleet-abc", "emufleet_abc"));
    assert!(avd_names_match("EmuFleet_ABC", "emufleet_abc"));
    assert!(avd_names_match(" emufleet_abc ", "emufleet_abc"));
    assert!(!avd_names_match("emufleet_abc", "emufleet_abz"));
    assert!(!avd_names_match("", ""), "an empty name matches nothing");
  }

  #[test]
  fn a_silent_console_is_not_treated_as_ours() {
    assert_eq!(ownership("emufleet_a", None), Ownership::Silent);
  }

  #[test]
  fn a_console_running_another_avd_is_refused() {
    assert_eq!(
      ownership("emufleet_a", Some("Pixel_8_API_34")),
      Ownership::Foreign("Pixel_8_API_34".to_string())
    );
  }

  #[test]
  fn our_own_console_is_recognised() {
    assert_eq!(ownership("emufleet_a", Some("emufleet_a")), Ownership::Ours);
    assert_eq!(ownership("emufleet-a", Some("emufleet_a")), Ownership::Ours);
  }

  #[tokio::test]
  async fn stopping_a_device_with_no_port_touches_nothing() {
    let store = EmulatorStore::new();
    let outcome = store
      .stop(
        std::path::Path::new("/nonexistent-sdk"),
        "instance-1",
        0,
        "emufleet_a",
      )
      .await;
    assert_eq!(outcome, StopOutcome::NotRunning);
    assert!(store.ports.taken_ports().is_empty());
  }

  #[tokio::test]
  async fn a_silent_console_still_releases_the_port_and_the_handle() {
    let store = EmulatorStore::new();
    store.ports.reserve(5554);
    // No SDK at that path, so `adb` cannot run and the console stays silent.
    let outcome = store
      .stop(
        std::path::Path::new("/nonexistent-emufleet-sdk"),
        "instance-1",
        5554,
        "emufleet_a",
      )
      .await;
    assert_eq!(outcome, StopOutcome::NotRunning);
    assert!(
      store.ports.taken_ports().is_empty(),
      "a port whose emulator is gone must return to the pool"
    );
  }

  #[test]
  fn a_failed_spawn_gives_the_port_back() {
    let test_log = tempfile::TempDir::new().expect("tempdir");
    let store = EmulatorStore::new();
    // No SDK there, so `emulator` cannot be spawned.
    let error = store
      .start(LaunchSpec {
        sdk_path: std::path::Path::new("/nonexistent-emufleet-sdk"),
        avd_name: "emufleet_a",
        instance_id: "instance-1",
        headless: true,
        boot: &crate::snapshot::LaunchPlan::default(),
        extra_flags: &[],
        log_path: &test_log.path().join("emulator.log"),
      })
      .expect_err("spawn must fail");
    assert!(error.contains("Failed to start emulator"), "{error}");
    assert!(
      store.ports.taken_ports().is_empty(),
      "a port taken for a launch that never happened must be reclaimed"
    );
    assert!(!store.is_running_instance("instance-1"));
  }

  /// Two starts of one device, overlapping. The second must be refused while
  /// the first is still inside its spawn, or two QEMU processes exist and only
  /// the second is tracked.
  #[test]
  fn a_second_start_cannot_slip_in_while_the_first_is_still_spawning() {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::mpsc;

    let store = Arc::new(EmulatorStore::new());
    let spawns = Arc::new(AtomicUsize::new(0));
    let (entered_tx, entered_rx) = mpsc::channel();

    let first = {
      let store = Arc::clone(&store);
      let spawns = Arc::clone(&spawns);
      std::thread::spawn(move || {
        store.start_with(
          LaunchSpec {
            sdk_path: std::path::Path::new("/nonexistent-emufleet-sdk"),
            avd_name: "emufleet_a",
            instance_id: "instance-1",
            headless: true,
            boot: &crate::snapshot::LaunchPlan::default(),
            extra_flags: &[],
            log_path: std::path::Path::new("never-opened.log"),
          },
          |_, _, _| {
            spawns.fetch_add(1, Ordering::SeqCst);
            entered_tx.send(()).expect("signal");
            // Long enough for the second start to be attempted mid-spawn.
            std::thread::sleep(std::time::Duration::from_millis(300));
            long_lived_child()
          },
        )
      })
    };

    entered_rx
      .recv()
      .expect("the first start reached its spawn");
    let second = store.start_with(
      LaunchSpec {
        sdk_path: std::path::Path::new("/nonexistent-emufleet-sdk"),
        avd_name: "emufleet_a",
        instance_id: "instance-1",
        headless: true,
        boot: &crate::snapshot::LaunchPlan::default(),
        extra_flags: &[],
        log_path: std::path::Path::new("never-opened.log"),
      },
      |_, _, _| {
        spawns.fetch_add(1, Ordering::SeqCst);
        long_lived_child()
      },
    );

    let launched = first.join().expect("thread").expect("first start");
    let error = second.expect_err("the second start must be refused");
    assert!(error.contains("already running"), "{error}");
    assert_eq!(
      spawns.load(Ordering::SeqCst),
      1,
      "a second emulator must never be spawned for one instance"
    );
    assert_eq!(
      store.ports.taken_ports(),
      vec![launched.console_port],
      "the refused start must not have taken a second port"
    );
    assert!(store.is_running_instance("instance-1"));
    store.kill_all();
  }

  fn long_lived_child() -> Result<std::process::Child, String> {
    proc::hidden_command(if cfg!(windows) { "cmd" } else { "sh" })
      .args(if cfg!(windows) {
        ["/C", "ping -n 60 127.0.0.1 > NUL"]
      } else {
        ["-c", "sleep 60"]
      })
      .stdout(std::process::Stdio::null())
      .spawn()
      .map_err(|e| e.to_string())
  }

  #[test]
  fn reaping_and_killing_an_empty_table_is_a_no_op() {
    let store = EmulatorStore::new();
    assert!(store.reap_finished().is_empty());
    assert_eq!(store.kill_all(), 0);
  }

  /// The async path returns only once the process is gone and the key is
  /// out of the table, with the wait itself on the blocking pool.
  #[tokio::test(flavor = "current_thread")]
  async fn the_async_kill_reaps_the_process_off_the_runtime() {
    let store = EmulatorStore::new();
    let child = long_lived_child().expect("spawn a long-lived child");
    store
      .processes
      .lock()
      .expect("lock")
      .insert("instance-1".to_string(), child);

    assert!(store.kill_instance_async("instance-1").await);
    assert!(!store.is_running_instance("instance-1"));
    assert!(!store.kill_instance_async("instance-1").await);
  }

  #[test]
  fn kill_all_empties_the_table_and_counts_what_it_stopped() {
    let store = EmulatorStore::new();
    for id in ["a", "b"] {
      store
        .processes
        .lock()
        .expect("lock")
        .insert(id.to_string(), long_lived_child().expect("spawn"));
    }
    assert_eq!(store.kill_all(), 2);
    assert!(!store.is_running_instance("a"));
    assert_eq!(store.kill_all(), 0);
  }
}
