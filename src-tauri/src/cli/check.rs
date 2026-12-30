//! `emufleet check`: what a working setup still needs, each part with the
//! command that adds it.

use super::{Args, Failure, app, print, print_json};
use crate::commands::setup::setup_state;
use crate::config::ConfigStore;
use crate::device::DeviceStore;
use crate::paths;
use crate::sdk::host_ready;
use serde_json::{Value, json};

const FIX_VIRTUALIZATION: &str = if cfg!(target_os = "macos") {
  "EmuFleet needs Apple silicon, or an Intel Mac with Hypervisor support."
} else if cfg!(windows) {
  "Turn on Windows Hypervisor Platform in Windows Features and restart. If it is on, turn on VT-x \
or AMD-V in the firmware settings."
} else {
  "Turn on VT-x or AMD-V in the firmware settings, then: sudo usermod -aG kvm \"$USER\", and sign \
in again."
};
/// Runs as it is: a shell skips the comment.
const FIX_SETUP: &str = "emufleet setup --accept-licenses  # first ask the user to accept \
Google's Android SDK license";
const FIX_API: &str = "emufleet api on";

fn item(id: &str, ok: bool, detail: String, fix: &str) -> Value {
  json!({ "id": id, "ok": ok, "detail": detail, "fix": (!ok).then_some(fix) })
}

/// The report from what the checks found. Pure.
fn report(blockers: &[String], needs: &[String], enabled: bool, running: bool) -> Value {
  let computer = if blockers.is_empty() {
    "This computer can run the Android emulator.".to_string()
  } else {
    blockers.join(" ")
  };
  let part = |id: &str, parts: &[&str], there: &str, missing: &str| {
    let ok = !needs.iter().any(|need| parts.contains(&need.as_str()));
    let detail = if ok { there } else { missing };
    item(id, ok, detail.to_string(), FIX_SETUP)
  };
  let api = match (running, enabled) {
    (true, _) => "The local API and MCP server answer.",
    (false, true) => "The local API is on, and the app is closed.",
    (false, false) => "The local API and MCP server are off.",
  };
  let items = [
    item(
      "computer",
      blockers.is_empty(),
      computer,
      FIX_VIRTUALIZATION,
    ),
    part(
      "emulator",
      &["emulator", "platform_tools"],
      "The Android emulator is installed.",
      "The Android emulator is not installed.",
    ),
    part(
      "device",
      &["device", "system_image"],
      "There is a device.",
      "There is no device.",
    ),
    item("api", running, api.to_string(), FIX_API),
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
  let state = match &app {
    Some(app) => app.get("/v1/setup").await?.into_result()?,
    None => serde_json::to_value(setup_state(&DeviceStore::new(paths::devices_dir())))
      .map_err(|e| e.to_string())?,
  };
  let needs: Vec<String> = state["needs"]
    .as_array()
    .into_iter()
    .flatten()
    .filter_map(|need| need.as_str().map(str::to_string))
    .collect();
  let host = tokio::task::spawn_blocking(host_ready::check_offline)
    .await
    .map_err(|e| format!("The computer check stopped: {e}"))?;
  let enabled = ConfigStore::load().get().api.enabled;
  let report = report(&host.blockers, &needs, enabled, app.is_some());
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

  fn needs(list: &[&str]) -> Vec<String> {
    list.iter().map(ToString::to_string).collect()
  }

  #[test]
  fn a_ready_computer_names_no_command() {
    let report = report(&[], &[], true, true);
    assert_eq!(report["ready"], true);
    assert!(!text(&report).contains("missing"));
    assert!(report["items"][0]["fix"].is_null());
  }

  #[test]
  fn each_missing_part_has_the_command_that_adds_it() {
    let report = report(&[], &needs(&["emulator", "device"]), false, false);
    assert_eq!(report["ready"], false);
    let fixes: Vec<&str> = report["items"]
      .as_array()
      .expect("items")
      .iter()
      .filter_map(|item| item["fix"].as_str())
      .collect();
    assert_eq!(fixes, [FIX_SETUP, FIX_SETUP, FIX_API]);
    assert!(text(&report).contains("missing  There is no device.\n"));
  }

  #[test]
  fn a_blocker_is_shown_with_its_own_fix() {
    let report = report(&["No virtualization.".to_string()], &[], true, true);
    assert_eq!(report["items"][0]["detail"], "No virtualization.");
    assert_eq!(report["items"][0]["fix"], FIX_VIRTUALIZATION);
  }
}
