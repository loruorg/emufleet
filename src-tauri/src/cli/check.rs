//! `emufleet check`: what a working setup still needs, each part with the
//! command that adds it.

use super::{Args, Failure, app, print, print_json};
use crate::commands::setup::setup_state;
use crate::config::ConfigStore;
use crate::device::DeviceStore;
use crate::paths;
use crate::sdk::{host_ready, installer};
use serde_json::{Value, json};

const FIX_KVM_ACCESS: &str = "sudo usermod -aG kvm \"$USER\"  # then sign in again. In a CI job, \
where nobody can: sudo chmod 666 /dev/kvm";
const FIX_DISK: &str = "Free some space, or set EMUFLEET_DATA_DIR to a folder on a larger disk.";

/// `kvm`: Linux has the KVM device, so only the access to it can be missing.
/// Pure.
fn fix_virtualization(kvm: bool) -> &'static str {
  if cfg!(target_os = "macos") {
    "EmuFleet needs Apple silicon, or an Intel Mac with Hypervisor support."
  } else if cfg!(windows) {
    "Turn on Windows Hypervisor Platform in Windows Features and restart. If it is on, turn on \
VT-x or AMD-V in the firmware settings."
  } else if kvm {
    FIX_KVM_ACCESS
  } else {
    "Turn on VT-x or AMD-V in the firmware settings."
  }
}
/// Runs as it is: a shell skips the comment.
const FIX_SETUP: &str = "emufleet setup --accept-licenses  # first ask the user to accept \
Google's Android SDK license";
const FIX_API: &str = "emufleet api on";

fn item(id: &str, ok: bool, detail: String, fix: &str) -> Value {
  json!({ "id": id, "ok": ok, "detail": detail, "fix": (!ok).then_some(fix) })
}

/// What the checks found.
struct Found {
  blockers: Vec<String>,
  kvm: bool,
  /// The free disk, or why it is not enough.
  disk: Result<String, String>,
  needs: Vec<String>,
  api_enabled: bool,
  api_running: bool,
}

/// Pure.
fn report(found: &Found) -> Value {
  let blockers = &found.blockers;
  let computer = if blockers.is_empty() {
    "This computer can run the Android emulator.".to_string()
  } else {
    blockers.join(" ")
  };
  let (Ok(disk) | Err(disk)) = &found.disk;
  let part = |id: &str, parts: &[&str], there: &str, missing: &str| {
    let ok = !found
      .needs
      .iter()
      .any(|need| parts.contains(&need.as_str()));
    let detail = if ok { there } else { missing };
    item(id, ok, detail.to_string(), FIX_SETUP)
  };
  let api = match (found.api_running, found.api_enabled) {
    (true, _) => "The local API and MCP server answer.",
    (false, true) => "The local API is on, and the app is closed.",
    (false, false) => "The local API and MCP server are off.",
  };
  let items = [
    item(
      "computer",
      blockers.is_empty(),
      computer,
      fix_virtualization(found.kvm),
    ),
    item("disk", found.disk.is_ok(), disk.clone(), FIX_DISK),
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

/// A computer that is set up needs no more disk for it.
fn disk(needs: &[String]) -> Result<String, String> {
  let free = installer::free_space_bytes(&paths::sdk_dir());
  if !needs.is_empty() {
    host_ready::disk_note(free, host_ready::TYPICAL_DOWNLOAD_BYTES, true)?;
  }
  Ok(match free {
    Some(free) => format!("The disk has {} free.", installer::format_bytes(free)),
    None => "The free disk could not be read.".to_string(),
  })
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
  let report = report(&Found {
    blockers: host.blockers,
    kvm: cfg!(target_os = "linux") && std::path::Path::new("/dev/kvm").exists(),
    disk: disk(&needs),
    needs,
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
      blockers: Vec::new(),
      kvm: true,
      disk: Ok("The disk has 90.0 GB free.".to_string()),
      needs: Vec::new(),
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
      needs: vec!["emulator".to_string(), "device".to_string()],
      api_enabled: false,
      api_running: false,
      ..found()
    });
    assert_eq!(report["ready"], false);
    assert_eq!(fixes(&report), [FIX_SETUP, FIX_SETUP, FIX_API]);
    assert!(text(&report).contains("missing  There is no device.\n"));
  }

  #[test]
  fn a_blocker_and_a_full_disk_are_shown_with_their_own_fixes() {
    let report = report(&Found {
      blockers: vec!["No virtualization.".to_string()],
      disk: Err("Too full.".to_string()),
      ..found()
    });
    assert_eq!(report["items"][0]["detail"], "No virtualization.");
    assert_eq!(report["items"][1]["detail"], "Too full.");
    assert_eq!(fixes(&report), [fix_virtualization(true), FIX_DISK]);
  }

  #[test]
  #[cfg(target_os = "linux")]
  fn a_kvm_device_without_access_is_no_firmware_setting() {
    assert_eq!(fix_virtualization(true), FIX_KVM_ACCESS);
    assert!(!fix_virtualization(false).contains("usermod"));
  }
}
