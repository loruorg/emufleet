//! Quit, and close the apps.
//!
//! Android apps are part of EmuFleet, so they end with it. A quit with open
//! apps asks first, and then they get a moment to save. A restart into an
//! update asks the same question in its own words ([`ask_before_restart`])
//! and gets ready the same way ([`wind_down`]).

use crate::compat::engine;
use std::sync::atomic::{AtomicBool, Ordering};
use tauri::AppHandle;
use tauri_plugin_dialog::{DialogExt, MessageDialogButtons, MessageDialogKind};

/// Set once a quit has been decided, so the exit it starts is not asked
/// about again.
static QUITTING: AtomicBool = AtomicBool::new(false);
/// Set once the final cleanup has run.
static SHUT_DOWN: AtomicBool = AtomicBool::new(false);
/// Set while the question is on screen, so a second close does not open a
/// second dialog.
static ASKING: AtomicBool = AtomicBool::new(false);

struct Prompt {
  title: &'static str,
  yes: &'static str,
}

const QUIT_PROMPT: Prompt = Prompt {
  title: "Quit EmuFleet?",
  yes: "Quit",
};

const RESTART_PROMPT: Prompt = Prompt {
  title: "Restart to Update?",
  yes: "Restart",
};

/// The question when `open` apps are open. Pure.
fn question(open: usize) -> String {
  match open {
    1 => "1 app is open. It closes when EmuFleet quits.".to_string(),
    n => format!("{n} apps are open. They close when EmuFleet quits."),
  }
}

/// The main window or the app menu asked to quit. Returns true when that must
/// wait for the question.
pub fn hold(app: &AppHandle) -> bool {
  if QUITTING.load(Ordering::SeqCst) || engine().open_count() == 0 {
    return false;
  }
  let handle = app.clone();
  ask(app, &QUIT_PROMPT, move |yes| {
    if yes {
      quit(&handle);
    }
  });
  true
}

/// Show the question and hand the answer to `then`. While one is on screen a
/// second one is not shown, and `then` is dropped without an answer.
fn ask(app: &AppHandle, prompt: &'static Prompt, then: impl FnOnce(bool) + Send + 'static) {
  if ASKING.swap(true, Ordering::SeqCst) {
    return;
  }
  app
    .dialog()
    .message(question(engine().open_count()))
    .title(prompt.title)
    .kind(MessageDialogKind::Warning)
    .buttons(MessageDialogButtons::OkCancelCustom(
      prompt.yes.to_string(),
      "Cancel".to_string(),
    ))
    .show(move |yes| {
      ASKING.store(false, Ordering::SeqCst);
      then(yes);
    });
}

/// Before a restart into an update: may the open apps close? Nothing open
/// means nothing to ask. False when the user cancels, or when another
/// question is already on screen.
pub async fn ask_before_restart(app: &AppHandle) -> bool {
  if engine().open_count() == 0 {
    return true;
  }
  let (answer, answered) = tokio::sync::oneshot::channel();
  ask(app, &RESTART_PROMPT, move |yes| {
    let _ = answer.send(yes);
  });
  answered.await.unwrap_or(false)
}

/// Get ready for an exit that the caller starts, such as a restart into an
/// update. The exit is not asked about again. False when a quit is already
/// under way. [`abandon`] undoes it when the exit does not happen.
pub async fn wind_down() -> bool {
  if QUITTING.swap(true, Ordering::SeqCst) {
    return false;
  }
  close_apps().await;
  true
}

/// The exit that [`wind_down`] prepared did not happen: the next close asks
/// again.
pub fn abandon() {
  engine().stay();
  QUITTING.store(false, Ordering::SeqCst);
}

fn quit(app: &AppHandle) {
  let handle = app.clone();
  tauri::async_runtime::spawn(async move {
    if wind_down().await {
      handle.exit(0);
    }
  });
}

/// End the apps. All of them get the time to save at once.
async fn close_apps() {
  let closed = tauri::async_runtime::spawn_blocking(|| engine().shut_down()).await;
  if let Err(error) = closed {
    log::warn!("could not close the Android apps: {error}");
  }
}

/// End everything that this process owns, at once. For the exit itself: by
/// then [`wind_down`] has closed the apps, and this only catches what is
/// left. Idempotent, because the close, the exit request and the exit itself
/// all end here.
pub fn shut_down_now(handle: &AppHandle) {
  if SHUT_DOWN.swap(true, Ordering::SeqCst) {
    return;
  }
  crate::api::shutdown(handle);
  engine().shut_down();
  crate::egress::service::release_all();
}

#[cfg(test)]
mod tests {
  use super::question;

  #[test]
  fn the_question_says_what_closes() {
    assert_eq!(question(1), "1 app is open. It closes when EmuFleet quits.");
    assert_eq!(
      question(2),
      "2 apps are open. They close when EmuFleet quits."
    );
  }
}
