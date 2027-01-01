//! `emufleet setup`: the Android files that apps need, without a click.
//!
//! The app does the work, so its window shows the same progress. This
//! process starts it and follows it.

use super::{Args, Failure, app, print, print_json};
use crate::compat;
use serde_json::{Value, json};
use std::time::Duration;

const POLL: Duration = Duration::from_secs(1);
const APPS: &str = "/v1/apps";

const NEEDS_CONSENT: &str = "Setup downloads files under Google's Android SDK license. \
Ask the user, then run: emufleet setup --accept-licenses";

/// One line for a step of the setup.
fn progress(setup: &Value) -> String {
  let megabytes = |value: &Value| value.as_u64().unwrap_or(0) / 1_000_000;
  let (done, total) = (megabytes(&setup["done"]), megabytes(&setup["total"]));
  if setup["offline"] == true {
    return "The connection is lost. Setup tries again by itself.".to_string();
  }
  match setup["stage"].as_str() {
    // Every tenth part, so a log stays short.
    Some("program" | "download") if total > 0 => {
      format!("Downloading: {}0% of {total} MB", done * 10 / total)
    }
    Some("verify") => "Checking the download".to_string(),
    Some("unpack") => "Unpacking".to_string(),
    Some("prepare") => "Preparing".to_string(),
    _ => "Starting".to_string(),
  }
}

pub async fn run(mut args: Args) -> Result<(), Failure> {
  let as_json = args.flag("--json");
  let accept = args.flag("--accept-licenses");
  args.done()?;

  let running = app::running().await?;
  let app = match running {
    Some(app) => app,
    // The app must not open only to say that a yes is missing.
    None if !accept && !compat::has_files() => {
      return Err(Failure::Failed(NEEDS_CONSENT.to_string()));
    }
    None => app::turn_on(None).await?,
  };
  let mut state = app.get(APPS).await?.into_result()?;
  if state["ready"] != true && state["setup"]["state"] != "running" {
    if !accept {
      return Err(Failure::Failed(NEEDS_CONSENT.to_string()));
    }
    let request = json!({ "accept_license": true });
    app
      .post("/v1/tools/set_up_computer_apps", &request)
      .await?
      .into_result()?;
    state = app.get(APPS).await?.into_result()?;
  }

  let mut said = String::new();
  while state["ready"] != true {
    let setup = &state["setup"];
    if setup["state"] == "failed" {
      let reason = setup["failure"]["message"]
        .as_str()
        .unwrap_or("Setup failed.");
      return Err(Failure::Failed(format!(
        "{reason} Run the command again: it continues where it stopped."
      )));
    }
    let line = progress(setup);
    if line != said {
      eprintln!("{line}");
      said = line;
    }
    tokio::time::sleep(POLL).await;
    state = app.get(APPS).await?.into_result()?;
  }
  if as_json {
    print_json(&json!({ "ready": true }));
  } else {
    print("Setup is done. Next: emufleet call add_computer_app\n");
  }
  Ok(())
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn progress_is_one_line_for_each_step() {
    let at = |stage: &str, done: u64| json!({ "state": "running", "stage": stage, "done": done, "total": 1_000_000_000_u64 });
    assert_eq!(
      progress(&at("download", 340_000_000)),
      "Downloading: 30% of 1000 MB"
    );
    assert_eq!(
      progress(&at("download", 310_000_000)),
      progress(&at("download", 340_000_000)),
      "small steps say nothing new"
    );
    assert_eq!(progress(&at("unpack", 1)), "Unpacking");
    assert_eq!(progress(&json!({ "state": "idle" })), "Starting");
  }
}
