//! In-app updates from the GitHub release feed.
//!
//! The feed is `latest.json` of the latest release; every package in it is
//! signed, and the plugin refuses one whose signature does not match the key in
//! `tauri.conf.json`. The steps are separate so the UI can show each one: a
//! check, a download with progress, then a restart. The restart goes through
//! the quit question ([`crate::lifecycle::quit`]): live devices keep running
//! or stop, as the user chooses, before the new version is installed.
//!
//! A copy that cannot replace itself ([`install::Install::Manual`]) gets the
//! release page instead.

pub mod install;

use crate::lifecycle::quit;
use install::Install;
use serde::Serialize;
use std::sync::Arc;
use tauri::AppHandle;
use tauri::ipc::Channel;
use tauri_plugin_updater::{Update, UpdaterExt};
use tokio::sync::Mutex;

/// Where people get a version by hand.
pub const RELEASES_URL: &str = "https://github.com/loruorg/emufleet/releases";

/// A new version the feed offers.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateInfo {
  pub version: String,
  pub current_version: String,
  /// RFC 3339, when the release was published.
  pub date: Option<String>,
  pub notes: Option<String>,
  pub install: Install,
  pub release_url: String,
}

/// Download progress, sent at most once per percent.
#[derive(Debug, Clone, Copy, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DownloadProgress {
  pub downloaded: u64,
  /// `None` when the server sends no length.
  pub total: Option<u64>,
}

/// The update found by the last check, and its verified package once
/// downloaded.
#[derive(Default)]
pub struct UpdaterState {
  pending: Mutex<Option<Pending>>,
}

struct Pending {
  update: Update,
  /// Shared, so the restart takes it without copying it.
  package: Option<Arc<[u8]>>,
}

fn release_url(version: &str) -> String {
  format!("{RELEASES_URL}/tag/v{version}")
}

fn install_kind(app: &AppHandle) -> Install {
  #[cfg(target_os = "linux")]
  let appimage = tauri::Manager::env(app)
    .appimage
    .map(std::path::PathBuf::from);
  #[cfg(not(target_os = "linux"))]
  let appimage: Option<std::path::PathBuf> = {
    let _ = app;
    None
  };
  install::current(appimage.as_deref())
}

/// A version as the feed writes it, so a page URL cannot be steered.
fn is_version(text: &str) -> bool {
  !text.is_empty()
    && text.len() <= 64
    && text
      .chars()
      .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '+'))
}

/// Ask the feed for a newer version. `None` when this is the latest.
pub async fn check(app: &AppHandle, state: &UpdaterState) -> Result<Option<UpdateInfo>, String> {
  let handle = app.clone();
  let updater = app
    .updater_builder()
    // Windows only: the installer replaces the running files, so the app
    // exits as soon as it starts. The quit has already been decided; this
    // stops what has to stop before the process goes.
    .on_before_exit(move || {
      quit::shut_down_now(&handle);
      handle.cleanup_before_exit();
    })
    .build()
    .map_err(|error| format!("The update check could not start: {error}"))?;
  let Some(update) = updater
    .check()
    .await
    .map_err(|error| format!("The update check failed: {error}"))?
  else {
    *state.pending.lock().await = None;
    return Ok(None);
  };
  let info = UpdateInfo {
    version: update.version.clone(),
    current_version: update.current_version.clone(),
    date: update
      .raw_json
      .get("pub_date")
      .and_then(|date| date.as_str())
      .map(str::to_string),
    notes: update.body.clone(),
    install: install_kind(app),
    release_url: release_url(&update.version),
  };
  let mut pending = state.pending.lock().await;
  // A second check for the same version keeps the package already fetched.
  let package = pending
    .take()
    .filter(|old| old.update.version == update.version)
    .and_then(|old| old.package);
  *pending = Some(Pending { update, package });
  Ok(Some(info))
}

/// Download and verify the package of the update the last check found.
pub async fn download(
  state: &UpdaterState,
  progress: &Channel<DownloadProgress>,
) -> Result<(), String> {
  let update = {
    let pending = state.pending.lock().await;
    let pending = pending.as_ref().ok_or("Check for updates first.")?;
    if pending.package.is_some() {
      return Ok(());
    }
    pending.update.clone()
  };
  let mut downloaded = 0u64;
  let mut sent_percent = None;
  let package = update
    .download(
      |chunk, total| {
        downloaded += chunk as u64;
        let percent = total.map(|total| downloaded * 100 / total.max(1));
        if percent.is_none() || percent != sent_percent {
          sent_percent = percent;
          let _ = progress.send(DownloadProgress { downloaded, total });
        }
      },
      || {},
    )
    .await
    .map_err(|error| format!("The download failed: {error}"))?;
  let mut pending = state.pending.lock().await;
  match pending.as_mut() {
    Some(current) if current.update.version == update.version => {
      current.package = Some(package.into());
      Ok(())
    }
    _ => Err("A newer check replaced this update. Download it again.".to_string()),
  }
}

/// Install the downloaded package and restart into it. Asks first when
/// devices are running. `Ok(false)` when the user cancels.
pub async fn restart(app: &AppHandle, state: &UpdaterState) -> Result<bool, String> {
  let (update, package) = {
    let pending = state.pending.lock().await;
    match pending.as_ref() {
      Some(Pending {
        update,
        package: Some(package),
      }) => (update.clone(), Arc::clone(package)),
      _ => return Err("Download the update first.".to_string()),
    }
  };
  let Some(devices) = quit::ask_before_restart(app).await else {
    return Ok(false);
  };
  if !quit::wind_down(app, devices).await {
    return Err("EmuFleet is already quitting.".to_string());
  }
  // On Windows this starts the installer and the process exits inside it.
  let installed = tauri::async_runtime::spawn_blocking(move || update.install(package))
    .await
    .map_err(|error| error.to_string())
    .and_then(|result| result.map_err(|error| error.to_string()));
  match installed {
    Ok(()) => {
      app.request_restart();
      Ok(true)
    }
    Err(error) => {
      quit::abandon();
      Err(format!("The update could not be installed: {error}"))
    }
  }
}

/// Open the release page of a version, or the list of releases.
pub fn open_release(app: &AppHandle, version: Option<&str>) -> Result<(), String> {
  use tauri_plugin_opener::OpenerExt;
  let url = match version {
    Some(version) if is_version(version) => release_url(version),
    Some(_) => return Err("Not a version.".to_string()),
    None => RELEASES_URL.to_string(),
  };
  app
    .opener()
    .open_url(url, None::<&str>)
    .map_err(|error| error.to_string())
}

#[cfg(test)]
mod tests {
  use super::{is_version, release_url};

  #[test]
  fn the_release_page_is_the_tag_of_the_version() {
    assert_eq!(
      release_url("0.2.0"),
      "https://github.com/loruorg/emufleet/releases/tag/v0.2.0"
    );
  }

  #[test]
  fn only_a_version_reaches_the_page_url() {
    assert!(is_version("0.2.0"));
    assert!(is_version("1.0.0-beta.1+build.5"));
    assert!(!is_version(""));
    assert!(!is_version("0.2.0/../../evil"));
    assert!(!is_version("0.2.0?x=1"));
  }
}
