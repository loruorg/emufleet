//! Quit, and leave the devices running.
//!
//! An emulator is its own process, so it can outlive the app. A quit with live
//! devices or recordings asks first: quit and leave the devices running, stop
//! them and quit, or cancel. A quit that stops them lets every emulator save,
//! as a Stop does, and only then exits. A quit that leaves them running
//! finishes the live recordings and exits; the next start finds the devices
//! again ([`crate::runtime::supervisor::reconcile`]). A kill of the app also
//! leaves them running, and is found the same way.
//!
//! A restart into an update asks the same question in its own words
//! ([`ask_before_restart`]) and gets ready the same way ([`wind_down`]).

use super::Fleet;
use crate::device::DeviceStore;
use crate::emulator::{EmulatorStore, STOP_GRACE};
use crate::runtime::{adb_server, supervisor, teardown};
use std::sync::atomic::{AtomicBool, Ordering};
use tauri::{AppHandle, Manager};
use tauri_plugin_dialog::{
  DialogExt, MessageDialogButtons, MessageDialogKind, MessageDialogResult,
};

/// Set once a quit has been decided, so the exit it starts is not asked
/// about again.
static QUITTING: AtomicBool = AtomicBool::new(false);
/// Set when the quit stops the devices. Without it, the exit leaves them
/// running.
static STOP_DEVICES: AtomicBool = AtomicBool::new(false);
/// Set once the final cleanup has run.
static SHUT_DOWN: AtomicBool = AtomicBool::new(false);
/// Set while the question is on screen, so a second close does not open a
/// second dialog.
static ASKING: AtomicBool = AtomicBool::new(false);

const CANCEL: &str = "Cancel";

/// What a decided quit does with the live devices.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Devices {
  Keep,
  Stop,
}

/// The words of the question. A quit and a restart into an update ask the
/// same thing.
struct Prompt {
  title: &'static str,
  keep: &'static str,
  stop: &'static str,
}

const QUIT_PROMPT: Prompt = Prompt {
  title: "Quit EmuFleet?",
  keep: "Quit",
  stop: "Stop Devices and Quit",
};

const RESTART_PROMPT: Prompt = Prompt {
  title: "Restart to Update?",
  keep: "Restart",
  stop: "Stop Devices and Restart",
};

/// What would stop if the app quit now.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct LiveWork {
  pub devices: usize,
  pub recordings: usize,
}

impl LiveWork {
  pub fn is_empty(&self) -> bool {
    self.devices == 0 && self.recordings == 0
  }

  /// The question the dialog asks. Pure.
  pub fn question(&self) -> String {
    let devices = match self.devices {
      0 => None,
      1 => Some(
        "1 device is running. It keeps running after EmuFleet quits, and EmuFleet shows it \
         again when it opens."
          .to_string(),
      ),
      n => Some(format!(
        "{n} devices are running. They keep running after EmuFleet quits, and EmuFleet shows \
         them again when it opens."
      )),
    };
    let recordings = match self.recordings {
      0 => None,
      1 => Some("1 recording is live. It stops when EmuFleet quits.".to_string()),
      n => Some(format!(
        "{n} recordings are live. They stop when EmuFleet quits."
      )),
    };
    match (devices, recordings) {
      (Some(d), Some(r)) => format!("{d} {r}"),
      (Some(one), None) | (None, Some(one)) => one,
      (None, None) => "Nothing is running.".to_string(),
    }
  }
}

fn live_work(app: &AppHandle) -> LiveWork {
  let devices = app
    .try_state::<DeviceStore>()
    .map(|store| {
      store
        .list()
        .iter()
        .filter(|device| device.status.is_active())
        .count()
    })
    .unwrap_or(0);
  LiveWork {
    devices,
    recordings: crate::capture::record::registry().live().len(),
  }
}

/// The main window asked to close. Returns true when the close must wait for
/// the question.
pub fn hold_close(app: &AppHandle) -> bool {
  if QUITTING.load(Ordering::SeqCst) || live_work(app).is_empty() {
    return false;
  }
  ask(app);
  true
}

/// The app asked to exit (the app menu, Cmd+Q). Returns true when the exit
/// must wait for the question.
pub fn hold_exit(app: &AppHandle) -> bool {
  hold_close(app)
}

fn ask(app: &AppHandle) {
  let handle = app.clone();
  question(app, &QUIT_PROMPT, move |choice| match choice {
    Some(Devices::Keep) => quit_keeping_devices(&handle),
    Some(Devices::Stop) => quit(&handle),
    None => {}
  });
}

/// Show the question once and hand the answer to `then`; `None` is Cancel.
/// While a question is on screen a second one is not shown and `then` is
/// dropped unanswered.
fn question(
  app: &AppHandle,
  prompt: &'static Prompt,
  then: impl FnOnce(Option<Devices>) + Send + 'static,
) {
  if ASKING.swap(true, Ordering::SeqCst) {
    return;
  }
  app
    .dialog()
    .message(live_work(app).question())
    .title(prompt.title)
    .kind(MessageDialogKind::Warning)
    .buttons(MessageDialogButtons::YesNoCancelCustom(
      prompt.keep.to_string(),
      prompt.stop.to_string(),
      CANCEL.to_string(),
    ))
    .show_with_result(move |result| {
      ASKING.store(false, Ordering::SeqCst);
      then(match result {
        MessageDialogResult::Yes => Some(Devices::Keep),
        MessageDialogResult::Custom(label) if label == prompt.keep => Some(Devices::Keep),
        MessageDialogResult::No => Some(Devices::Stop),
        MessageDialogResult::Custom(label) if label == prompt.stop => Some(Devices::Stop),
        _ => None,
      });
    });
}

/// Before a restart into an update: ask what happens to the live devices.
/// Nothing live means nothing to ask. `None` when the user cancels, or when
/// another question is already on screen.
pub async fn ask_before_restart(app: &AppHandle) -> Option<Devices> {
  if live_work(app).is_empty() {
    return Some(Devices::Keep);
  }
  let (answer, answered) = tokio::sync::oneshot::channel();
  question(app, &RESTART_PROMPT, move |choice| {
    let _ = answer.send(choice);
  });
  answered.await.ok().flatten()
}

/// Get ready for an exit that the caller starts, such as a restart into an
/// update: live recordings finish, and the devices stop or keep running. The
/// exit is not asked about again. False when a quit is already under way.
/// [`abandon`] undoes it when the exit does not happen.
pub async fn wind_down(app: &AppHandle, devices: Devices) -> bool {
  if QUITTING.swap(true, Ordering::SeqCst) {
    return false;
  }
  match devices {
    Devices::Keep => finish_recordings(app).await,
    Devices::Stop => {
      STOP_DEVICES.store(true, Ordering::SeqCst);
      stop_gracefully(app).await;
    }
  }
  true
}

/// The exit that [`wind_down`] prepared did not happen: the next close asks
/// again.
pub fn abandon() {
  STOP_DEVICES.store(false, Ordering::SeqCst);
  QUITTING.store(false, Ordering::SeqCst);
}

/// Quit and leave the devices running. Live recordings finish first, so
/// their files are whole.
pub fn quit_keeping_devices(app: &AppHandle) {
  if QUITTING.swap(true, Ordering::SeqCst) {
    return;
  }
  let handle = app.clone();
  tauri::async_runtime::spawn(async move {
    finish_recordings(&handle).await;
    handle.exit(0);
  });
}

async fn finish_recordings(app: &AppHandle) {
  if let Some(fleet) = Fleet::of(app) {
    let live: Vec<_> = fleet
      .devices
      .list()
      .into_iter()
      .filter(|device| device.status.is_active())
      .collect();
    futures_util::future::join_all(live.iter().map(crate::capture::record::finish_for_device))
      .await;
  }
}

/// Stop everything, give each emulator the time to save, then exit.
pub fn quit(app: &AppHandle) {
  if QUITTING.swap(true, Ordering::SeqCst) {
    return;
  }
  STOP_DEVICES.store(true, Ordering::SeqCst);
  let handle = app.clone();
  tauri::async_runtime::spawn(async move {
    stop_gracefully(&handle).await;
    handle.exit(0);
  });
}

async fn stop_gracefully(app: &AppHandle) {
  let Some(fleet) = Fleet::of(app) else {
    return;
  };
  let live: Vec<_> = fleet
    .devices
    .list()
    .into_iter()
    .filter(|device| device.status.is_active())
    .collect();
  for device in &live {
    if fleet.devices.mark_stopping(&device.id).unwrap_or(false) {
      fleet.announce(&device.id);
    }
  }
  futures_util::future::join_all(live.iter().map(crate::capture::record::finish_for_device)).await;
  let stopped = tauri::async_runtime::spawn_blocking(teardown::everything)
    .await
    .unwrap_or_default();
  if !stopped.is_empty() {
    log::info!("stopped on quit: {stopped}");
  }
  if let Some(sdk) = crate::sdk::detect_sdk() {
    let killed = fleet.emulator.shutdown_gracefully(&sdk, STOP_GRACE).await;
    log::info!("stopped {killed} emulator process(es) on quit");
  }
}

/// Stop every emulator this process owns and record it, at once. For the
/// exit itself: by then [`quit`] has stopped them gracefully, and this only
/// catches what is left. Idempotent.
pub fn shut_down_now(handle: &AppHandle) {
  // The close, the exit request and the exit itself all end here.
  if SHUT_DOWN.swap(true, Ordering::SeqCst) {
    return;
  }
  // Before the emulators, and unconditionally: a followed `adb logcat`, a
  // screen recording or a frame stream is a host child process that outlives
  // this one if nothing kills it.
  crate::api::shutdown(handle);
  crate::folder::stop_all();
  let stopped = teardown::everything();
  if !stopped.is_empty() {
    log::info!("stopped on exit: {stopped}");
  }
  // The emulators and EmuFleet's adb server stay when the quit leaves the
  // devices running. The records keep their status and port, so the next
  // start adopts them.
  let running = live_work(handle).devices;
  if running > 0 && !STOP_DEVICES.load(Ordering::SeqCst) {
    log::info!("{running} device(s) keep running after EmuFleet quits");
    return;
  }
  let sdk_path = crate::sdk::detect_sdk();
  if let (Some(devices), Some(emulator)) = (
    handle.try_state::<DeviceStore>(),
    handle.try_state::<EmulatorStore>(),
  ) {
    let stopped = supervisor::shutdown_all(sdk_path.as_deref(), &devices, &emulator);
    if stopped > 0 {
      log::info!("stopped {stopped} emulator(s) on exit");
    }
  }
  // EmuFleet's own adb server goes with the app.
  if let Some(sdk) = sdk_path {
    adb_server::kill(&sdk);
  }
}

/// Bring the main window back, for the dock and a second launch.
pub fn show_window(app: &AppHandle) {
  if let Some(window) = app.get_webview_window(crate::windows::MAIN) {
    let _ = window.show();
    let _ = window.unminimize();
    let _ = window.set_focus();
  }
}

#[cfg(test)]
mod tests {
  use super::LiveWork;

  #[test]
  fn the_question_says_what_stays_and_what_stops() {
    let one = LiveWork {
      devices: 1,
      recordings: 0,
    };
    assert!(
      one
        .question()
        .starts_with("1 device is running. It keeps running")
    );
    let both = LiveWork {
      devices: 3,
      recordings: 2,
    };
    let question = both.question();
    assert!(question.starts_with("3 devices are running. They keep running"));
    assert!(question.ends_with("2 recordings are live. They stop when EmuFleet quits."));
    assert!(LiveWork::default().is_empty());
    assert!(!one.is_empty());
  }
}
