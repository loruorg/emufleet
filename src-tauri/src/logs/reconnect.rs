//! Connect a logcat session again after the device comes back.
//!
//! A guest reboot ends `adb logcat`, but the emulator, its console port and
//! the user's interest in its log all stay. Before this, the stream ended and
//! the user had to see that and press Start again, and the new session began
//! with an empty buffer.
//!
//! Now the session stays live. It puts a divider in the log where the gap is,
//! tells the UI, and tries again every [`PAUSE`] for up to [`WINDOW`]: it
//! proves the console port is still this device, waits for the adb transport,
//! and starts a new stream into the same buffer. The new stream asks for the
//! lines since the last one it has (`-T <time>`), so nothing is shown twice.
//!
//! A stop or a device teardown ends the session as before: those kill the
//! stream with `stopped_by_us`, and a reconnect in progress sees that the
//! session is no longer live and ends.

use super::logcat::{LogcatConnection, LogcatSession, attach_stream, end_session, registry};
use crate::adb::Adb;
use crate::adb::serial;
use crate::adb::stream::{self, StreamClosed};
use crate::device::Device;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

/// How long a session waits for its device.
pub const WINDOW: Duration = Duration::from_secs(180);
/// The pause between two attempts.
pub const PAUSE: Duration = Duration::from_secs(2);
/// How long one attempt waits for the adb transport.
const TRANSPORT_WAIT: Duration = Duration::from_secs(10);
/// Reconnects in one session. A stream that ends again and again for another
/// cause must not loop for ever.
pub const MAX_RECONNECTS: u32 = 20;

/// What a session needs to connect again.
#[derive(Debug)]
pub struct Target {
  pub adb: Adb,
  /// The record the session was started for. Its AVD name is what proves the
  /// console port still belongs to this device.
  pub device: Device,
  pub reconnects: AtomicU32,
}

impl Target {
  pub fn new(adb: Adb, device: Device) -> Self {
    Self {
      adb,
      device,
      reconnects: AtomicU32::new(0),
    }
  }
}

/// The `adb logcat` argv for a resumed stream. Pure.
///
/// Any `-T` of the first start is dropped. With `since`, the stream asks for
/// the lines from that time on; without it, the device replays its buffer,
/// which after a reboot holds only the new boot.
pub fn resume_args(args: &[String], since: Option<&str>) -> Vec<String> {
  let mut out = Vec::with_capacity(args.len() + 2);
  let mut skip_value = false;
  for arg in args {
    if skip_value {
      skip_value = false;
      continue;
    }
    if arg == "-T" {
      skip_value = true;
      continue;
    }
    out.push(arg.clone());
  }
  if let Some(since) = since {
    // After `logcat -v threadtime`, before the buffers and filter terms.
    let at = out.len().min(3);
    out.insert(at, since.to_string());
    out.insert(at, "-T".to_string());
  }
  out
}

/// Try to connect again, off the stream's reader thread.
pub fn spawn(session: Arc<LogcatSession>, closed: StreamClosed) {
  tauri::async_runtime::spawn(async move { run(session, closed).await });
}

async fn run(session: Arc<LogcatSession>, mut closed: StreamClosed) {
  let Some(target) = session.reconnect.as_ref() else {
    end_session(&session, closed);
    return;
  };
  if target.reconnects.fetch_add(1, Ordering::SeqCst) >= MAX_RECONNECTS {
    end_session(&session, closed);
    return;
  }
  session.note("connection to the device lost");
  session.sink.connection(LogcatConnection {
    device_id: session.device_id.clone(),
    connected: false,
  });

  let deadline = Instant::now() + WINDOW;
  let mut attempt = 0u32;
  while Instant::now() < deadline {
    tokio::time::sleep(PAUSE).await;
    if !registry().is_live(&session) {
      // Stopped while it waited. Say so, so the UI does not wait for ever.
      closed.stopped_by_us = true;
      end_session(&session, closed);
      return;
    }
    let Ok(serial) = serial::resolve_device(&target.adb, &target.device).await else {
      continue;
    };
    if target
      .adb
      .wait_for_device(&serial, TRANSPORT_WAIT)
      .await
      .is_err()
    {
      continue;
    }
    attempt += 1;
    let stream_id = format!(
      "logcat:{}#{}",
      session.device_id,
      target.reconnects.load(Ordering::SeqCst) * 100 + attempt
    );
    let args = resume_args(&session.args, session.last_timestamp().as_deref());
    if let Err(error) = attach_stream(&target.adb, &serial, &session, &stream_id, &args) {
      log::warn!(
        "logcat for {} could not start again: {error}",
        session.device_id
      );
      continue;
    }
    if !registry().is_live(&session) {
      stream::registry().stop(&stream_id);
      return;
    }
    session.note("connected again");
    session.sink.connection(LogcatConnection {
      device_id: session.device_id.clone(),
      connected: true,
    });
    return;
  }
  log::info!(
    "logcat for {} did not come back within {}s",
    session.device_id,
    WINDOW.as_secs()
  );
  end_session(&session, closed);
}

#[cfg(test)]
mod tests {
  use super::*;

  fn args(items: &[&str]) -> Vec<String> {
    items.iter().map(|item| (*item).to_string()).collect()
  }

  #[test]
  fn a_resumed_stream_asks_for_the_lines_since_the_last_one() {
    let first = args(&["logcat", "-v", "threadtime", "-T", "1", "-b", "main", "*:W"]);
    assert_eq!(
      resume_args(&first, Some("11-15 10:02:11.482")),
      args(&[
        "logcat",
        "-v",
        "threadtime",
        "-T",
        "11-15 10:02:11.482",
        "-b",
        "main",
        "*:W"
      ])
    );
  }

  /// With no line seen yet, the device replays its buffer: after a reboot
  /// that is the new boot, which the user wants.
  #[test]
  fn with_no_last_line_the_buffer_is_replayed() {
    let first = args(&["logcat", "-v", "threadtime", "-T", "1"]);
    assert_eq!(
      resume_args(&first, None),
      args(&["logcat", "-v", "threadtime"])
    );
  }
}
