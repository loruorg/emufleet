//! `emufleet check`: what a working setup still needs, each part with the
//! command that adds it.

use super::{Args, Failure, app, print, print_json};
use crate::compat;
use crate::config::ConfigStore;
use crate::disk::space::{format_bytes, free_space_bytes};
use crate::paths;
use serde_json::{Value, json};

/// The Android files and what they need while they are unpacked.
const SETUP_BYTES: u64 = 4 * 1024 * 1024 * 1024;

const FIX_COMPUTER: &str = "Use a newer system.";
const FIX_DISK: &str = "Free some space, or set EMUFLEET_DATA_DIR to a folder on a larger disk.";
/// Runs as it is: a shell skips the comment.
const FIX_SETUP: &str = "emufleet setup --accept-licenses  # first ask the user to accept \
Google's Android SDK license";
const FIX_API: &str = "emufleet api on";

fn item(id: &str, ok: bool, detail: String, fix: &str) -> Value {
  json!({ "id": id, "ok": ok, "detail": detail, "fix": (!ok).then_some(fix) })
}

/// What the checks found.
struct Found {
  /// Why no app can run here.
  obstacle: Option<String>,
  free: Option<u64>,
  has_files: bool,
  api_enabled: bool,
  api_running: bool,
}

/// Pure.
fn report(found: &Found) -> Value {
  let computer = found
    .obstacle
    .clone()
    .unwrap_or_else(|| "This computer can run Android apps.".to_string());
  // A computer that is set up needs no more disk for it.
  let has_space = found.has_files || found.free.is_none_or(|free| free >= SETUP_BYTES);
  let disk = match found.free {
    Some(free) if has_space => format!("The disk has {} free.", format_bytes(free)),
    Some(free) => format!(
      "The disk has {} free, and setup needs {}.",
      format_bytes(free),
      format_bytes(SETUP_BYTES)
    ),
    None => "The free disk could not be read.".to_string(),
  };
  let files = if found.has_files {
    "The Android files are installed."
  } else {
    "The Android files are not installed."
  };
  let api = match (found.api_running, found.api_enabled) {
    (true, _) => "The local API and MCP server answer.",
    (false, true) => "The local API is on, and the app is closed.",
    (false, false) => "The local API and MCP server are off.",
  };
  let items = [
    item("computer", found.obstacle.is_none(), computer, FIX_COMPUTER),
    item("disk", has_space, disk, FIX_DISK),
    item("files", found.has_files, files.to_string(), FIX_SETUP),
    item("api", found.api_running, api.to_string(), FIX_API),
  ];
  let ready = items.iter().all(|item| item["ok"] == true);
  json!({ "ready": ready, "items": items })
}

fn text(report: &Value) -> String {
  let mut out = String::new();
  for item in report["items"].as_array().into_iter().flatten() {
    let mark = if item["ok"] == true {
      "ok     "
    } else {
      "missing"
    };
    out.push_str(&format!(
      "{mark}  {}\n",
      item["detail"].as_str().unwrap_or_default()
    ));
    if let Some(fix) = item["fix"].as_str() {
      out.push_str(&format!("         {fix}\n"));
    }
  }
  out
}

pub async fn run(mut args: Args) -> Result<(), Failure> {
  let as_json = args.flag("--json");
  args.done()?;
  let app = app::running().await?;
  let has_files = match &app {
    Some(app) => app.get("/v1/apps").await?.into_result()?["ready"] == true,
    None => compat::has_files(),
  };
  let (obstacle, free) = tokio::task::spawn_blocking(|| {
    let obstacle = compat::program::obstacle().map(|failure| failure.message);
    (obstacle, free_space_bytes(&paths::data_root()))
  })
  .await
  .map_err(|e| format!("The computer check stopped: {e}"))?;
  let report = report(&Found {
    obstacle,
    free,
    has_files,
    api_enabled: ConfigStore::load().get().api.enabled,
    api_running: app.is_some(),
  });
  if as_json {
    print_json(&report);
  } else {
    print(&text(&report));
  }
  if report["ready"] == true {
    Ok(())
  } else {
    Err(Failure::Reported)
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  fn found() -> Found {
    Found {
      obstacle: None,
      free: Some(90 << 30),
      has_files: true,
      api_enabled: true,
      api_running: true,
    }
  }

  fn fixes(report: &Value) -> Vec<&str> {
    let items = report["items"].as_array().expect("items");
    items.iter().filter_map(|i| i["fix"].as_str()).collect()
  }

  #[test]
  fn a_ready_computer_names_no_command() {
    let report = report(&found());
    assert_eq!(report["ready"], true);
    assert!(!text(&report).contains("missing"));
    assert_eq!(fixes(&report), Vec::<&str>::new());
  }

  #[test]
  fn each_missing_part_has_the_command_that_adds_it() {
    let report = report(&Found {
      has_files: false,
      api_enabled: false,
      api_running: false,
      ..found()
    });
    assert_eq!(report["ready"], false);
    assert_eq!(fixes(&report), [FIX_SETUP, FIX_API]);
    assert!(text(&report).contains("missing  The Android files are not installed.\n"));
  }

  #[test]
  fn an_old_computer_and_a_full_disk_are_shown_with_their_own_fixes() {
    let full = Found {
      obstacle: Some("Too old.".to_string()),
      free: Some(1 << 30),
      has_files: false,
      ..found()
    };
    let shown = report(&full);
    assert_eq!(shown["items"][0]["detail"], "Too old.");
    assert_eq!(fixes(&shown), [FIX_COMPUTER, FIX_DISK, FIX_SETUP]);
    // The files are there, so the disk is large enough.
    let shown = report(&Found {
      has_files: true,
      ..full
    });
    assert_eq!(fixes(&shown), [FIX_COMPUTER]);
  }
}
