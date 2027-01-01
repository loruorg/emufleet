//! What the engine needs from the rest of EmuFleet: a window to tell. Tests
//! have their own.

use super::model::{App, Problem, Setup};
use crate::phones::model::{Move, Phone};
use futures_util::future::BoxFuture;
use tauri::{AppHandle, Emitter};

pub const SETUP_EVENT: &str = "compat-setup";
pub const APP_EVENT: &str = "compat-app";
pub const REMOVED_EVENT: &str = "compat-app-removed";
pub const PROBLEM_EVENT: &str = "compat-problem";
pub const PHONE_EVENT: &str = "phone";
pub const PHONE_REMOVED_EVENT: &str = "phone-removed";
pub const PHONE_MOVE_EVENT: &str = "phone-move";

/// Something that the interface shows has changed.
#[derive(Debug, Clone, PartialEq)]
pub enum Change {
  Setup(Setup),
  App(Box<App>),
  Removed(String),
  Problem(Problem),
  Phone(Box<Phone>),
  PhoneRemoved(String),
  PhoneMoved(Box<Move>),
}

pub trait Host: Send + Sync {
  fn tell(&self, change: Change);
  /// The permission to bring the window of another program to the front.
  /// Only a Wayland compositor asks for one, and it gives it to the window
  /// that a person has just used.
  fn activation_token(&self) -> BoxFuture<'_, Option<String>> {
    Box::pin(async { None })
  }
}

impl Host for AppHandle {
  fn tell(&self, change: Change) {
    let sent = match change {
      Change::Setup(setup) => self.emit(SETUP_EVENT, setup),
      Change::App(app) => self.emit(APP_EVENT, app),
      Change::Removed(id) => self.emit(REMOVED_EVENT, id),
      Change::Problem(problem) => self.emit(PROBLEM_EVENT, problem),
      Change::Phone(phone) => self.emit(PHONE_EVENT, phone),
      Change::PhoneRemoved(id) => self.emit(PHONE_REMOVED_EVENT, id),
      Change::PhoneMoved(step) => self.emit(PHONE_MOVE_EVENT, step),
    };
    if let Err(error) = sent {
      log::warn!("could not tell the windows about an app or a phone: {error}");
    }
  }

  #[cfg(target_os = "linux")]
  fn activation_token(&self) -> BoxFuture<'_, Option<String>> {
    Box::pin(wayland::activation_token(self))
  }
}

#[cfg(target_os = "linux")]
mod wayland {
  use gtk::gdk::Display;
  use gtk::gio::prelude::AppLaunchContextExt;
  use gtk::gio::{AppInfo, AppInfoCreateFlags};
  use gtk::prelude::ObjectExt;
  use std::time::Duration;
  use tauri::AppHandle;

  const LIMIT: Duration = Duration::from_secs(1);

  /// GTK asks the compositor, and only on its own thread.
  pub async fn activation_token(app: &AppHandle) -> Option<String> {
    let (sender, token) = tokio::sync::oneshot::channel();
    app
      .run_on_main_thread(move || {
        let _ = sender.send(ask());
      })
      .ok()?;
    let token = tokio::time::timeout(LIMIT, token).await.ok()?.ok()?;
    if token.is_none() {
      log::info!("the compositor gave no permission to bring a window to the front");
    }
    token
  }

  fn ask() -> Option<String> {
    let display = Display::default()?;
    if display.type_().name() != "GdkWaylandDisplay" {
      return None;
    }
    let program = AppInfo::create_from_commandline("bareapk", None, AppInfoCreateFlags::NONE);
    let context = display.app_launch_context()?;
    let token = context.startup_notify_id(Some(&program.ok()?), &[])?;
    Some(token.to_string())
  }
}
