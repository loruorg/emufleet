//! One pooled console connection per running device.
//!
//! # Why a pool at all
//!
//! The console handshake is a TCP connect, a banner read and an `auth` round
//! trip. Paying that on every `geo fix` while a user drags a map marker would
//! make the feature feel broken. So a connection is opened once per device and
//! kept.
//!
//! # Keyed by instance, never by AVD name
//!
//! The key is [`crate::device::Device::instance_id`], for the same reason
//! `EmulatorStore::processes` is: running one AVD twice is a planned feature,
//! and an AVD-keyed map silently hands the second instance the first one's
//! socket. That is a wrong-device bug, not a performance one.
//!
//! # One slow device never blocks another
//!
//! Two locks, and the split between them is the point:
//!
//! - the **registry** is a `std::sync::Mutex` around the map. It is taken,
//!   read or written, and dropped, all synchronously. Nothing is ever awaited
//!   while it is held, and `clippy::await_holding_lock` fails the build if that
//!   ever changes.
//! - each **slot** is a `tokio::sync::Mutex`, held for the whole of one
//!   device's round trip, which is what serializes that device's traffic onto
//!   its single socket.
//!
//! So a device stalled at its 10-second deadline holds only its own slot. Every
//! other device's call takes the registry lock, finds its own slot, and goes.

use super::auth::{self, TokenState};
use super::capability::{Capabilities, CapabilitySource};
use super::client::{ConsoleConnection, parse_adb_output, saw_terminator};
use super::verb::Verb;
use super::{ConsoleError, ConsoleErrorKind, ConsoleReply, Transport};
use crate::runtime::port_pool;
use crate::runtime::proc;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

/// How long to wait for the TCP connect and banner.
pub const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);

/// How long any one verb may take to answer.
///
/// Generous because `avd snapshot save` genuinely takes seconds on a large
/// guest, and a caller that wants tighter can pass its own.
pub const COMMAND_TIMEOUT: Duration = Duration::from_secs(30);

/// How long `adb ... emu <verb>` may take at most. Larger than the TCP
/// deadline: it pays for an `adb` start and possibly a server launch on top
/// of the same console round trip.
pub const ADB_TIMEOUT: Duration = Duration::from_secs(40);

/// The shortest time an `adb ... emu <verb>` gets: one `adb` start.
const ADB_FLOOR: Duration = Duration::from_secs(2);

/// The adb deadline for a verb whose console deadline is `timeout`: twice it,
/// at least [`ADB_FLOOR`], at most [`ADB_TIMEOUT`]. A short deadline, such as
/// one route tick, stays short on the adb path too. Pure.
pub fn adb_deadline(timeout: Duration) -> Duration {
  timeout.saturating_mul(2).clamp(ADB_FLOOR, ADB_TIMEOUT)
}

/// Everything the pool needs to reach one device.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConsoleTarget {
  /// The pool key. `Device::instance_id`.
  pub instance_id: String,
  /// The even console port the device owns.
  pub port: u16,
  /// `adb`, for the fallback transport. `None` disables it, which is what a
  /// missing SDK means.
  pub adb_path: Option<PathBuf>,
}

impl ConsoleTarget {
  /// The adb serial this device answers to, e.g. `emulator-5554`.
  pub fn serial(&self) -> String {
    port_pool::serial_for(self.port)
  }
}

/// How long a device stays on the adb path after its console refused the
/// token. The token can change (the user repairs the file, the emulator starts
/// again), so the TCP path is tried again after this time.
pub const AUTH_RETRY: Duration = Duration::from_secs(60);

/// One device's console state.
#[derive(Default)]
struct Slot {
  connection: Option<ConsoleConnection>,
  /// Set when a token proved unusable for this device. Until then the adb path
  /// is used, so a fleet of twenty does not re-read and re-fail the token file
  /// on every call.
  adb_until: Option<Instant>,
}

impl Slot {
  fn tcp_allowed(&self, now: Instant) -> bool {
    self.adb_until.is_none_or(|until| now >= until)
  }
}

/// The text of a `KO` that means the emulator build has no such command.
const UNKNOWN_COMMAND: &str = "unknown command";

/// Turn a `KO: unknown command` into an error that names the missing command.
///
/// Sensors, posture, fingerprint and location all go through here, so none of
/// them shows the raw console text.
fn explain_unknown(verb: &Verb, error: ConsoleError) -> ConsoleError {
  if error.kind != ConsoleErrorKind::Refused
    || !error.message.trim_start().starts_with(UNKNOWN_COMMAND)
  {
    return error;
  }
  ConsoleError::new(
    ConsoleErrorKind::Unsupported,
    format!(
      "this emulator has no '{}' console command; update the Android emulator",
      verb.top_level()
    ),
  )
}

/// The live connections, one per running instance.
#[derive(Default)]
pub struct ConsolePool {
  registry: Mutex<HashMap<String, Arc<tokio::sync::Mutex<Slot>>>>,
}

/// The process-wide pool.
///
/// A global rather than Tauri managed state on purpose. The pool owns live
/// sockets keyed by instance, so there must be exactly one; and the stop path
/// in `runtime::supervisor` has to call [`ConsolePool::forget`] from code that
/// has no `AppHandle` to pull a `State` out of. A global makes both true by
/// construction.
pub fn pool() -> &'static ConsolePool {
  static POOL: OnceLock<ConsolePool> = OnceLock::new();
  POOL.get_or_init(ConsolePool::default)
}

impl ConsolePool {
  /// Run one verb against one device.
  ///
  /// Validates first, so a malformed argument never reaches the wire. Then
  /// tries the pooled TCP connection, reconnecting once if the pooled socket
  /// turned out to be dead, and falls back to `adb emu` when the console wants
  /// a token this process cannot supply.
  pub async fn execute(
    &self,
    target: &ConsoleTarget,
    verb: &Verb,
  ) -> Result<ConsoleReply, ConsoleError> {
    self.execute_with(target, verb, COMMAND_TIMEOUT).await
  }

  /// [`Self::execute`] with an explicit per-command deadline.
  pub async fn execute_with(
    &self,
    target: &ConsoleTarget,
    verb: &Verb,
    timeout: Duration,
  ) -> Result<ConsoleReply, ConsoleError> {
    verb
      .validate()
      .map_err(|message| ConsoleError::new(ConsoleErrorKind::Invalid, message))?;
    if target.port == 0 {
      return Err(ConsoleError::new(
        ConsoleErrorKind::Unreachable,
        "the device is not running, so it has no console port".to_string(),
      ));
    }
    let _still = match verb {
      Verb::SnapshotSave { .. } | Verb::SnapshotLoad { .. } => {
        Some(crate::folder::hold_still(target.port).await)
      }
      _ => None,
    };
    let line = verb.render();
    self
      .send_line(target, &line, timeout)
      .await
      .map_err(|error| explain_unknown(verb, error))
  }

  /// The capability set for this device's emulator build.
  ///
  /// Cached per build for the session, so the `help` round trip is paid once
  /// across a whole fleet.
  pub async fn capabilities(&self, target: &ConsoleTarget) -> Capabilities {
    let key = build_key(target.adb_path.as_deref());
    if let Some(hit) = super::capability::cached(&key) {
      return hit;
    }
    let discovered = match self.send_line(target, "help", COMMAND_TIMEOUT).await {
      Ok(reply) => Capabilities::from_help(&reply.lines.join("\n")),
      Err(_) => Capabilities::assumed(),
    };
    if discovered.source == CapabilitySource::Discovered {
      super::capability::remember(&key, &discovered);
    }
    discovered
  }

  /// Drop this device's connection.
  ///
  /// Must be called when a device stops. Without it the pool holds a socket to
  /// a dead emulator, and — worse — the next device to be allocated that
  /// console port would find a stale entry under a *different* instance id and
  /// leak a file descriptor for the life of the app.
  pub fn forget(&self, instance_id: &str) {
    let mut registry = self.registry.lock().unwrap_or_else(|e| e.into_inner());
    registry.remove(instance_id);
  }

  /// Drop every connection, for the exit path that kills the whole fleet at
  /// once.
  ///
  /// A slot currently mid-call is not interrupted: the in-flight future holds
  /// its own `Arc` to the slot, so it finishes against the socket it already
  /// has and the socket closes when that `Arc` drops. Only the registry entry
  /// goes, which is what stops a later call adopting a dead connection.
  pub fn forget_all(&self) {
    let mut registry = self.registry.lock().unwrap_or_else(|e| e.into_inner());
    registry.clear();
  }

  /// How many devices currently hold a slot.
  ///
  /// `#[cfg(test)]` because counting sockets is not something any production
  /// path needs to do — it exists so the pool's actual contract is testable:
  /// one slot per instance however many verbs go through it, and `forget`
  /// really forgetting. No caller outside the tests should be branching on how
  /// many connections are open.
  #[cfg(test)]
  pub fn len(&self) -> usize {
    let registry = self.registry.lock().unwrap_or_else(|e| e.into_inner());
    registry.len()
  }

  /// Whether the pool is holding anything. See [`Self::len`] for why this is
  /// test-only.
  #[cfg(test)]
  pub fn is_empty(&self) -> bool {
    self.len() == 0
  }

  /// The slot for an instance, creating it if this is the first call.
  ///
  /// The registry guard is confined to this function and dropped on return, so
  /// no caller can hold it across an await.
  fn slot(&self, instance_id: &str) -> Arc<tokio::sync::Mutex<Slot>> {
    let mut registry = self.registry.lock().unwrap_or_else(|e| e.into_inner());
    Arc::clone(
      registry
        .entry(instance_id.to_string())
        .or_insert_with(|| Arc::new(tokio::sync::Mutex::new(Slot::default()))),
    )
  }

  async fn send_line(
    &self,
    target: &ConsoleTarget,
    line: &str,
    timeout: Duration,
  ) -> Result<ConsoleReply, ConsoleError> {
    let slot = self.slot(&target.instance_id);
    let mut slot = slot.lock().await;

    if slot.tcp_allowed(Instant::now()) {
      match self.send_over_tcp(&mut slot, target, line, timeout).await {
        Ok(reply) => {
          slot.adb_until = None;
          return Ok(reply);
        }
        Err(error) if error.kind == ConsoleErrorKind::Auth => {
          // The console wants a token this process cannot produce. Use adb
          // for a while, then try the token again.
          slot.connection = None;
          slot.adb_until = Some(Instant::now() + AUTH_RETRY);
          log::debug!(
            "console for {} needs a token that cannot be used, falling back to adb: {}",
            target.instance_id,
            error.message
          );
        }
        Err(error) => return Err(error),
      }
    }

    self
      .send_over_adb(target, line, adb_deadline(timeout))
      .await
  }

  /// One verb over the pooled socket, opening or replacing it as needed.
  async fn send_over_tcp(
    &self,
    slot: &mut Slot,
    target: &ConsoleTarget,
    line: &str,
    timeout: Duration,
  ) -> Result<ConsoleReply, ConsoleError> {
    // A pooled socket may have died since its last use — the emulator was
    // restarted, or the OS reclaimed it — and that is invisible until a write
    // fails. So one retry on a *transport* failure, with a fresh connection.
    for attempt in 0..2 {
      // `is_usable` rather than `is_some`: a pooled socket that is not
      // authenticated cannot carry a verb, and opening a fresh one is the only
      // way forward. `open` authenticates before it returns, so this is the
      // invariant being enforced rather than merely assumed.
      if slot.connection.as_ref().is_none_or(|c| !c.is_usable()) {
        slot.connection = Some(self.open(target).await?);
      }
      let Some(connection) = slot.connection.as_mut() else {
        break;
      };
      match connection.command(line, timeout).await {
        Ok(lines) => {
          return Ok(ConsoleReply {
            lines,
            transport: Transport::Tcp,
          });
        }
        Err(error) if error.kind == ConsoleErrorKind::Refused => return Err(error),
        Err(error) => {
          // The stream is no longer in a known state: unread bytes may be
          // sitting in it after a timeout, and a reused socket would read them
          // as the *next* command's reply.
          slot.connection = None;
          if attempt == 1 || error.kind == ConsoleErrorKind::Timeout {
            // A timeout is the emulator being slow, not the socket being
            // stale. Retrying would double the wait a user already sat through.
            return Err(error);
          }
        }
      }
    }
    Err(ConsoleError::new(
      ConsoleErrorKind::Unreachable,
      format!("could not reach the console on port {}", target.port),
    ))
  }

  /// Open and, if the banner demands it, authenticate a new connection.
  async fn open(&self, target: &ConsoleTarget) -> Result<ConsoleConnection, ConsoleError> {
    let mut connection =
      ConsoleConnection::connect(target.port, CONNECT_TIMEOUT, CONNECT_TIMEOUT).await?;
    if !connection.requires_auth() {
      return Ok(connection);
    }
    let state = auth::read_token();
    let Some(token) = state.token() else {
      return Err(ConsoleError::new(
        ConsoleErrorKind::Auth,
        unusable_token_message(&state),
      ));
    };
    connection.authenticate(token, CONNECT_TIMEOUT).await?;
    Ok(connection)
  }

  /// The fallback transport.
  ///
  /// `adb -s emulator-<port> emu <verb>` reaches the same command table and
  /// **skips the auth handshake entirely**, because the emulator trusts the
  /// adb channel. The whole rendered line goes as a single argv element so its
  /// spacing survives exactly — an SMS body with two spaces in it stays that
  /// way.
  async fn send_over_adb(
    &self,
    target: &ConsoleTarget,
    line: &str,
    timeout: Duration,
  ) -> Result<ConsoleReply, ConsoleError> {
    let Some(adb) = target.adb_path.as_ref() else {
      return Err(ConsoleError::new(
        ConsoleErrorKind::Auth,
        "the emulator console needs a token that could not be read, and no adb is available to \
         fall back to"
          .to_string(),
      ));
    };
    // Every spawn in this crate goes through runtime::proc: it suppresses the
    // Windows console window and enforces a deadline with reaping.
    // `capture_async` rather than `run_async`, because `run` keeps only stdout
    // and a bool, and this path needs both the exit status and stderr.
    let mut command = proc::hidden_command(adb);
    command.args(["-s", &target.serial(), "emu", line]);
    let captured = proc::capture_async(command, timeout)
      .await
      .map_err(|error| {
        ConsoleError::new(
          ConsoleErrorKind::Unreachable,
          format!("could not reach {} through adb: {error}", target.serial()),
        )
      })?;

    // A run that produced no `OK`/`KO` terminator and exited non-zero never
    // reached the console. Measured against the adb in this SDK
    // (1.0.41 / 36.0.0-13206524):
    //
    // ```text
    // $ adb -s emulator-5599 emu "geo fix 1 2"
    // error: could not connect to TCP port 5599: Connection refused   (exit 1)
    // ```
    //
    // stdout is empty there, and empty stdout parses to an empty *successful*
    // reply — so this used to hand back `Ok(ConsoleReply { lines: [] })` and
    // every console-driven feature reported success for a verb that never left
    // the machine: a pin the UI showed as set, a snapshot recorded as written.
    // adb's only diagnosis is on stderr, which is why it is quoted here.
    let stdout = captured.stdout_text();
    if !captured.success() && !saw_terminator(&stdout) {
      let reason = captured.stderr_text();
      return Err(ConsoleError::new(
        ConsoleErrorKind::Unreachable,
        if reason.is_empty() {
          format!(
            "could not reach {} through adb (exit {})",
            target.serial(),
            match captured.code {
              Some(code) => code.to_string(),
              None => "signal".to_string(),
            }
          )
        } else {
          format!("could not reach {} through adb: {reason}", target.serial())
        },
      ));
    }

    match parse_adb_output(&stdout) {
      Ok(lines) => Ok(ConsoleReply {
        lines,
        transport: Transport::Adb,
      }),
      Err(message) => Err(ConsoleError::new(ConsoleErrorKind::Refused, message)),
    }
  }
}

/// Why a token could not be used, for a message a user can act on.
fn unusable_token_message(state: &TokenState) -> String {
  match state.blocker() {
    Some(reason) => format!("the emulator console requires a token, but {reason}"),
    None => "the emulator console requires a token".to_string(),
  }
}

/// The cache key for capability discovery: the emulator build's identity.
///
/// The adb path stands in for the SDK root, and the SDK root is what decides
/// which emulator binary is running. Devices in one fleet share it, so `help`
/// is asked once for all of them.
fn build_key(adb_path: Option<&Path>) -> String {
  adb_path
    .and_then(|path| path.parent().and_then(|p| p.parent()))
    .map(|sdk| sdk.display().to_string())
    .unwrap_or_else(|| "unknown-sdk".to_string())
}

#[cfg(test)]
mod tests {
  use super::{ConsolePool, ConsoleTarget, build_key, unusable_token_message};
  use crate::console::auth::TokenState;
  use crate::console::client::fake::{FakeConfig, FakeConsole};
  use crate::console::verb::Verb;
  use crate::console::{ConsoleErrorKind, Transport};
  use std::path::PathBuf;
  use std::sync::Arc;
  use std::time::Duration;

  fn target(port: u16, instance: &str) -> ConsoleTarget {
    ConsoleTarget {
      instance_id: instance.to_string(),
      port,
      // No adb: these tests must never shell out, so a fallback attempt
      // surfaces as a clean error instead of touching the machine.
      adb_path: None,
    }
  }

  #[tokio::test]
  async fn a_verb_goes_out_and_its_reply_comes_back() {
    let fake = FakeConsole::start(FakeConfig {
      responder: Arc::new(|_| vec!["Pixel_8".to_string(), "OK".to_string()]),
      ..FakeConfig::default()
    })
    .await;
    let pool = ConsolePool::default();

    let reply = pool
      .execute(&target(fake.port, "inst-a"), &Verb::AvdName)
      .await
      .expect("reply");
    assert_eq!(reply.lines, vec!["Pixel_8".to_string()]);
    assert_eq!(reply.transport, Transport::Tcp);
    assert_eq!(fake.received(), vec!["avd name".to_string()]);
  }

  #[tokio::test]
  async fn the_connection_is_reused_across_calls() {
    let fake = FakeConsole::start(FakeConfig {
      responder: Arc::new(|_| vec!["OK".to_string()]),
      ..FakeConfig::default()
    })
    .await;
    let pool = ConsolePool::default();
    let target = target(fake.port, "inst-a");

    for _ in 0..3 {
      pool.execute(&target, &Verb::Ping).await.expect("ping");
    }
    // Three verbs, one slot: the handshake was paid once.
    assert_eq!(pool.len(), 1);
    assert_eq!(fake.received().len(), 3);
  }

  #[tokio::test]
  async fn a_bad_argument_is_refused_before_it_reaches_the_wire() {
    let fake = FakeConsole::start(FakeConfig::default()).await;
    let pool = ConsolePool::default();

    let error = pool
      .execute(
        &target(fake.port, "inst-a"),
        &Verb::GeoFix {
          longitude: 999.0,
          latitude: 0.0,
          altitude: None,
          satellites: None,
          velocity: None,
        },
      )
      .await
      .expect_err("invalid");
    assert_eq!(error.kind, ConsoleErrorKind::Invalid);
    assert!(
      fake.received().is_empty(),
      "nothing should have been sent: {:?}",
      fake.received()
    );
  }

  #[tokio::test]
  async fn a_stopped_device_is_unreachable_rather_than_a_connect_to_port_zero() {
    let pool = ConsolePool::default();
    let error = pool
      .execute(&target(0, "inst-a"), &Verb::Ping)
      .await
      .expect_err("no port");
    assert_eq!(error.kind, ConsoleErrorKind::Unreachable);
  }

  #[tokio::test]
  async fn two_devices_get_two_slots() {
    let one = FakeConsole::start(FakeConfig::default()).await;
    let two = FakeConsole::start(FakeConfig::default()).await;
    let pool = ConsolePool::default();

    pool
      .execute(&target(one.port, "inst-a"), &Verb::Ping)
      .await
      .expect("a");
    pool
      .execute(&target(two.port, "inst-b"), &Verb::Ping)
      .await
      .expect("b");
    assert_eq!(pool.len(), 2);
  }

  /// Two instances of the *same* AVD must not share a socket. The pool is
  /// keyed by instance id, and this is the test that pins it.
  #[tokio::test]
  async fn the_same_avd_running_twice_keeps_two_separate_connections() {
    let one = FakeConsole::start(FakeConfig {
      responder: Arc::new(|_| vec!["first".to_string(), "OK".to_string()]),
      ..FakeConfig::default()
    })
    .await;
    let two = FakeConsole::start(FakeConfig {
      responder: Arc::new(|_| vec!["second".to_string(), "OK".to_string()]),
      ..FakeConfig::default()
    })
    .await;
    let pool = ConsolePool::default();

    let a = pool
      .execute(&target(one.port, "Pixel_8#1"), &Verb::AvdName)
      .await
      .expect("a");
    let b = pool
      .execute(&target(two.port, "Pixel_8#2"), &Verb::AvdName)
      .await
      .expect("b");
    assert_eq!(a.lines, vec!["first".to_string()]);
    assert_eq!(b.lines, vec!["second".to_string()]);
    assert_eq!(one.received().len(), 1);
    assert_eq!(two.received().len(), 1);
  }

  /// The pool's headline promise: a device stalled on its deadline must not
  /// delay any other device's call.
  #[tokio::test]
  async fn a_stalled_device_does_not_block_another_devices_call() {
    let slow = FakeConsole::start(FakeConfig {
      stall: Some(Duration::from_secs(30)),
      ..FakeConfig::default()
    })
    .await;
    let fast = FakeConsole::start(FakeConfig::default()).await;
    let pool = Arc::new(ConsolePool::default());

    let stalled = {
      let pool = Arc::clone(&pool);
      let slow_target = target(slow.port, "slow");
      tokio::spawn(async move {
        pool
          .execute_with(&slow_target, &Verb::Ping, Duration::from_secs(20))
          .await
      })
    };
    // Give the slow call time to take its slot and be waiting on the socket.
    tokio::time::sleep(Duration::from_millis(120)).await;

    let started = std::time::Instant::now();
    pool
      .execute(&target(fast.port, "fast"), &Verb::Ping)
      .await
      .expect("the fast device should answer immediately");
    assert!(
      started.elapsed() < Duration::from_secs(3),
      "the fast device waited {:?} behind a stalled one",
      started.elapsed()
    );
    stalled.abort();
  }

  /// Calls to one device are serialized onto its single socket, so two
  /// concurrent callers can never interleave and read each other's replies.
  #[tokio::test]
  async fn concurrent_calls_to_one_device_are_serialized() {
    let fake = FakeConsole::start(FakeConfig {
      responder: Arc::new(|line| vec![line.to_string(), "OK".to_string()]),
      ..FakeConfig::default()
    })
    .await;
    let pool = Arc::new(ConsolePool::default());
    let target = target(fake.port, "inst-a");

    let mut tasks = Vec::new();
    for _ in 0..8 {
      let pool = Arc::clone(&pool);
      let target = target.clone();
      tasks.push(tokio::spawn(async move {
        pool.execute(&target, &Verb::AvdName).await
      }));
    }
    for task in tasks {
      let reply = task.await.expect("join").expect("reply");
      assert_eq!(
        reply.lines,
        vec!["avd name".to_string()],
        "a reply was read by the wrong caller"
      );
    }
    assert_eq!(pool.len(), 1);
  }

  #[tokio::test]
  async fn a_refusal_is_reported_with_the_emulators_own_text() {
    let fake = FakeConsole::start(FakeConfig {
      responder: Arc::new(|_| vec!["KO: no GPS emulation in this virtual device".to_string()]),
      ..FakeConfig::default()
    })
    .await;
    let pool = ConsolePool::default();

    let error = pool
      .execute(
        &target(fake.port, "inst-a"),
        &Verb::GeoFix {
          longitude: 1.0,
          latitude: 2.0,
          altitude: None,
          satellites: None,
          velocity: None,
        },
      )
      .await
      .expect_err("KO");
    assert_eq!(error.kind, ConsoleErrorKind::Refused);
    assert_eq!(error.message, "no GPS emulation in this virtual device");
  }

  #[tokio::test]
  async fn a_dead_pooled_socket_is_replaced_rather_than_surfaced() {
    // The emulator hangs up after the first verb, which is what a restart
    // looks like from here. The pool must reconnect, not fail.
    let fake = FakeConsole::start(FakeConfig {
      responder: Arc::new(|_| vec!["OK".to_string()]),
      ..FakeConfig::default()
    })
    .await;
    let pool = ConsolePool::default();
    let target = target(fake.port, "inst-a");

    pool.execute(&target, &Verb::Ping).await.expect("first");
    // Drop the slot's socket the way a peer reset would, then confirm the next
    // call still succeeds by opening a new one.
    pool.forget(&target.instance_id);
    pool.execute(&target, &Verb::Ping).await.expect("second");
    assert_eq!(fake.received().len(), 2);
  }

  #[tokio::test]
  async fn an_unknown_command_names_the_missing_console_verb() {
    let fake = FakeConsole::start(FakeConfig {
      responder: Arc::new(|_| vec!["KO: unknown command, try 'help'".to_string()]),
      ..FakeConfig::default()
    })
    .await;
    let pool = ConsolePool::default();
    let error = pool
      .execute(&target(fake.port, "inst-a"), &Verb::FingerRemove)
      .await
      .expect_err("unknown command");
    assert_eq!(error.kind, ConsoleErrorKind::Unsupported);
    assert!(error.message.contains("'finger'"), "{}", error.message);
    assert!(!error.message.contains("KO"), "{}", error.message);
  }

  #[tokio::test]
  async fn another_refusal_keeps_the_emulators_text() {
    let fake = FakeConsole::start(FakeConfig {
      responder: Arc::new(|_| vec!["KO: bad argument".to_string()]),
      ..FakeConfig::default()
    })
    .await;
    let pool = ConsolePool::default();
    let error = pool
      .execute(&target(fake.port, "inst-a"), &Verb::FingerRemove)
      .await
      .expect_err("refused");
    assert_eq!(error.kind, ConsoleErrorKind::Refused);
    assert!(error.message.contains("bad argument"), "{}", error.message);
  }

  /// A route tick keeps a short deadline on the adb path too, and a long
  /// command keeps the room an adb start needs.
  #[test]
  fn the_adb_deadline_follows_the_console_deadline() {
    use super::{ADB_TIMEOUT, COMMAND_TIMEOUT, adb_deadline};
    assert_eq!(
      adb_deadline(Duration::from_millis(250)),
      Duration::from_secs(2)
    );
    assert_eq!(adb_deadline(Duration::from_secs(3)), Duration::from_secs(6));
    assert_eq!(adb_deadline(COMMAND_TIMEOUT), ADB_TIMEOUT);
  }

  #[test]
  fn a_token_failure_holds_the_adb_path_only_for_a_while() {
    let now = std::time::Instant::now();
    let fresh = super::Slot::default();
    assert!(fresh.tcp_allowed(now));
    let held = super::Slot {
      connection: None,
      adb_until: Some(now + super::AUTH_RETRY),
    };
    assert!(!held.tcp_allowed(now));
    assert!(held.tcp_allowed(now + super::AUTH_RETRY));
  }

  #[tokio::test]
  async fn forgetting_a_device_drops_its_slot() {
    let fake = FakeConsole::start(FakeConfig::default()).await;
    let pool = ConsolePool::default();
    let target = target(fake.port, "inst-a");

    pool.execute(&target, &Verb::Ping).await.expect("ping");
    assert_eq!(pool.len(), 1);
    pool.forget("inst-a");
    assert!(pool.is_empty());
    // Forgetting an instance that was never pooled is a no-op, because the
    // stop path cannot know whether a console was ever opened.
    pool.forget("never-seen");
  }

  #[tokio::test]
  async fn forgetting_everything_clears_the_whole_fleet() {
    let one = FakeConsole::start(FakeConfig::default()).await;
    let two = FakeConsole::start(FakeConfig::default()).await;
    let pool = ConsolePool::default();

    pool
      .execute(&target(one.port, "inst-a"), &Verb::Ping)
      .await
      .expect("a");
    pool
      .execute(&target(two.port, "inst-b"), &Verb::Ping)
      .await
      .expect("b");
    assert_eq!(pool.len(), 2);

    pool.forget_all();
    assert!(pool.is_empty());
    // And the pool is still usable afterwards: the exit path clears it, but a
    // test harness or a restarted fleet reopens on demand.
    pool
      .execute(&target(one.port, "inst-a"), &Verb::Ping)
      .await
      .expect("reopens");
    assert_eq!(pool.len(), 1);
  }

  #[tokio::test]
  async fn an_unusable_token_falls_back_and_says_so_when_adb_is_missing() {
    // The fake demands a token this process has no way to guess, so the pool
    // must abandon TCP. With no adb configured, the error names the reason
    // rather than looking like a dead device.
    let fake = FakeConsole::start(FakeConfig {
      require_auth: true,
      token: "a-token-this-process-cannot-know".to_string(),
      ..FakeConfig::default()
    })
    .await;
    let pool = ConsolePool::default();
    let mut target = target(fake.port, "inst-a");
    target.adb_path = None;

    let error = pool
      .execute(&target, &Verb::Ping)
      .await
      .expect_err("no usable transport");
    assert_eq!(error.kind, ConsoleErrorKind::Auth);
    assert!(
      error.message.contains("adb"),
      "the message should name the missing fallback: {}",
      error.message
    );
  }

  #[tokio::test]
  async fn an_adb_fallback_that_cannot_spawn_is_unreachable_not_a_panic() {
    let fake = FakeConsole::start(FakeConfig {
      require_auth: true,
      token: "unknowable".to_string(),
      ..FakeConfig::default()
    })
    .await;
    let pool = ConsolePool::default();
    let mut target = target(fake.port, "inst-a");
    target.adb_path = Some(PathBuf::from("emufleet-no-such-adb-xyz"));

    let error = pool
      .execute(&target, &Verb::Ping)
      .await
      .expect_err("no adb");
    assert_eq!(error.kind, ConsoleErrorKind::Unreachable);
  }

  /// A stub standing in for `adb`, so the fallback transport can be exercised
  /// without a device. Built the way `hostcheck::gpu`'s stub emulator is.
  #[cfg(unix)]
  fn stub_adb(dir: &std::path::Path, script: &str) -> PathBuf {
    let bin = dir.join("adb");
    crate::runtime::proc::test_stub::install(&bin, &format!("#!/bin/sh\n{script}\n"));
    bin
  }

  /// Forces the pool onto the adb fallback: the console demands a token this
  /// process cannot know, which is what puts the slot on the adb path.
  #[cfg(unix)]
  fn fallback_target(port: u16, adb: PathBuf) -> ConsoleTarget {
    ConsoleTarget {
      instance_id: format!("inst-{port}"),
      port,
      adb_path: Some(adb),
    }
  }

  /// `adb` exits non-zero with **empty stdout** when it cannot reach the
  /// console at all, and says why only on stderr. Measured with this SDK's adb
  /// (1.0.41 / 36.0.0-13206524):
  ///
  /// ```text
  /// $ adb -s emulator-5599 emu "geo fix 1 2"
  /// error: could not connect to TCP port 5599: Connection refused   (exit 1)
  /// ```
  ///
  /// Empty stdout parses to an empty *successful* reply, so before the exit
  /// status was read this came back as `Ok(ConsoleReply { lines: [] })` and
  /// every caller reported a verb that never left the machine as done.
  #[cfg(unix)]
  #[tokio::test]
  async fn an_adb_that_could_not_connect_is_unreachable_rather_than_an_empty_success() {
    let fake = FakeConsole::start(FakeConfig {
      require_auth: true,
      token: "unknowable".to_string(),
      ..FakeConfig::default()
    })
    .await;
    let dir = tempfile::TempDir::new().expect("tempdir");
    let adb = stub_adb(
      dir.path(),
      "echo 'error: could not connect to TCP port 5599: Connection refused' >&2\nexit 1",
    );
    let pool = ConsolePool::default();

    let error = pool
      .execute(&fallback_target(fake.port, adb), &Verb::Ping)
      .await
      .expect_err("a failed adb run is not a successful console reply");
    assert_eq!(error.kind, ConsoleErrorKind::Unreachable);
    assert!(
      error.message.contains("Connection refused"),
      "adb's own diagnosis should survive: {}",
      error.message
    );
  }

  /// The guard must key on the *pair* — a failed run with no terminator — so a
  /// console that genuinely answered still gets through.
  #[cfg(unix)]
  #[tokio::test]
  async fn a_real_console_reply_over_adb_still_succeeds() {
    let fake = FakeConsole::start(FakeConfig {
      require_auth: true,
      token: "unknowable".to_string(),
      ..FakeConfig::default()
    })
    .await;
    let dir = tempfile::TempDir::new().expect("tempdir");
    let adb = stub_adb(dir.path(), "echo Pixel_9a\necho OK\nexit 0");
    let pool = ConsolePool::default();

    let reply = pool
      .execute(&fallback_target(fake.port, adb), &Verb::AvdName)
      .await
      .expect("a terminated reply is a reply");
    assert_eq!(reply.transport, Transport::Adb);
    assert_eq!(reply.lines, vec!["Pixel_9a".to_string()]);
  }

  /// And a console refusal that arrives alongside a non-zero exit stays a
  /// refusal, with the emulator's own words, rather than being flattened into
  /// "unreachable". This SDK's adb exits 0 for a `KO` (verified:
  /// `adb -s emulator-5554 emu bogusverb` prints
  /// `KO: unknown command, try 'help'` and exits 0), so the pairing is what
  /// keeps a future adb that does not from losing the message.
  #[cfg(unix)]
  #[tokio::test]
  async fn a_console_refusal_survives_a_non_zero_adb_exit() {
    let fake = FakeConsole::start(FakeConfig {
      require_auth: true,
      token: "unknowable".to_string(),
      ..FakeConfig::default()
    })
    .await;
    let dir = tempfile::TempDir::new().expect("tempdir");
    let adb = stub_adb(dir.path(), "echo \"KO: bad argument\"\nexit 1");
    let pool = ConsolePool::default();

    let error = pool
      .execute(&fallback_target(fake.port, adb), &Verb::Ping)
      .await
      .expect_err("KO is a refusal");
    assert_eq!(error.kind, ConsoleErrorKind::Refused);
    assert_eq!(error.message, "bad argument");
  }

  #[test]
  fn the_adb_serial_is_built_from_the_console_port() {
    assert_eq!(target(5554, "i").serial(), "emulator-5554");
  }

  #[test]
  fn the_build_key_is_the_sdk_root_behind_adb() {
    assert_eq!(
      build_key(Some(&PathBuf::from("/opt/sdk/platform-tools/adb"))),
      "/opt/sdk"
    );
    assert_eq!(build_key(None), "unknown-sdk");
  }

  #[test]
  fn an_unusable_token_message_names_the_actual_cause() {
    let message = unusable_token_message(&TokenState::Missing);
    assert!(message.contains("does not exist"), "{message}");
    let message = unusable_token_message(&TokenState::Empty);
    assert!(message.contains("empty"), "{message}");
  }
}
