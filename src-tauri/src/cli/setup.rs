//! `emufleet setup`: the first-run setup of the app, without a click.
//!
//! The app does the work, so its window shows the same progress. This
//! process starts it through `POST /v1/setup` and follows `GET /v1/setup`.

use super::{Args, Failure, app, print, print_json};
use crate::commands::setup::setup_state;
use crate::device::DeviceStore;
use crate::paths;
use serde_json::{Value, json};
use std::time::Duration;

const POLL: Duration = Duration::from_secs(1);

const NEEDS_CONSENT: &str = "Setup downloads packages under Google's Android SDK license. \
Ask the user, then run: emufleet setup --accept-licenses";

/// Whether setup has something to download and no yes to the license. Pure.
fn needs_consent(state: &Value) -> bool {
  state["ready"] != true && state["licenses_accepted"] != true
}

fn megabytes(value: &Value) -> u64 {
  value.as_u64().unwrap_or(0) / 1_000_000
}

/// One line for a step of the run, or `None` when there is nothing new to
/// say.
fn progress(status: &Value) -> Option<String> {
  let last = &status["last"];
  let message = last["message"].as_str()?;
  let done = megabytes(&status["downloaded_bytes"]);
  let total = megabytes(&status["download_bytes"]);
  if last["stage"] == "downloading" && total > 0 {
    // Every tenth part, so a log stays short.
    return Some(format!(
      "Downloading: {}0% of {total} MB",
      done * 10 / total
    ));
  }
  Some(message.to_string())
}

pub async fn run(mut args: Args) -> Result<(), Failure> {
  let as_json = args.flag("--json");
  let accept = args.flag("--accept-licenses");
  let image = args.value("--image")?;
  args.done()?;

  let app = match app::running().await? {
    Some(app) => app,
    None => {
      // The app must not open only to say that a yes is missing.
      let state = serde_json::to_value(setup_state(&DeviceStore::new(paths::devices_dir())))
        .map_err(|e| e.to_string())?;
      if !accept && needs_consent(&state) {
        return Err(Failure::Failed(NEEDS_CONSENT.to_string()));
      }
      app::turn_on(None).await?
    }
  };
  let before = app.get("/v1/setup").await?.into_result()?;
  if before["running"] != true {
    if !accept && needs_consent(&before) {
      return Err(Failure::Failed(NEEDS_CONSENT.to_string()));
    }
    let request = json!({ "accept_licenses": accept, "image": image });
    app.post("/v1/setup", &request).await?.into_result()?;
  }

  let mut said = String::new();
  loop {
    let status = app.get("/v1/setup").await?.into_result()?;
    if let Some(line) = progress(&status).filter(|line| *line != said) {
      eprintln!("{line}");
      said = line;
    }
    if status["running"] == true {
      tokio::time::sleep(POLL).await;
      continue;
    }
    if status["last"]["stage"] == "failed" {
      let reason = status["last"]["message"]
        .as_str()
        .unwrap_or("Setup failed.");
      return Err(Failure::Failed(
        if status["last"]["failure"]["kind"] == "download" {
          format!("{reason} Run the command again: it continues where it stopped.")
        } else {
          reason.to_string()
        },
      ));
    }
    if as_json {
      print_json(&status);
    } else {
      print("Setup is done. Next: emufleet call list_devices\n");
    }
    return Ok(());
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn only_a_download_without_a_yes_needs_consent() {
    let state =
      |ready: bool, accepted: bool| json!({ "ready": ready, "licenses_accepted": accepted });
    assert!(needs_consent(&state(false, false)));
    assert!(!needs_consent(&state(false, true)));
    assert!(!needs_consent(&state(true, false)));
  }

  #[test]
  fn progress_is_one_line_for_each_step() {
    let at = |stage: &str, done: u64| {
      json!({
        "running": true,
        "downloaded_bytes": done,
        "download_bytes": 1_000_000_000_u64,
        "last": { "stage": stage, "message": "Checking this computer" },
      })
    };
    assert_eq!(
      progress(&at("checking_host", 0)).as_deref(),
      Some("Checking this computer")
    );
    assert_eq!(
      progress(&at("downloading", 340_000_000)).as_deref(),
      Some("Downloading: 30% of 1000 MB")
    );
    assert_eq!(
      progress(&at("downloading", 310_000_000)),
      progress(&at("downloading", 340_000_000)),
      "small steps say nothing new"
    );
    assert_eq!(progress(&json!({ "running": false, "last": null })), None);
  }
}
