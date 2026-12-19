//! Open a URL or a deep link in the device:
//! `am start -a android.intent.action.VIEW -d <url>`.
//!
//! `am start` exits 0 even when nothing opens the link. Measured on an API 34
//! image: `nosuchscheme://x` prints `Error: Activity not started, unable to
//! resolve Intent { ... }` and exits 0. So the reply is read, not the exit
//! code.

use crate::adb::shell::{self, Quoting};
use crate::adb::{Adb, serial::Serial};
use std::time::Duration;

/// The longest link accepted, in bytes.
pub const MAX_BYTES: usize = 4096;

const TIMEOUT: Duration = Duration::from_secs(20);

/// Check a link from a user or a script, and return it as it is to be sent.
///
/// A link needs a scheme (`https:`, `myapp:`), and no spaces or control
/// characters: the device shell gets it quoted, but `am` reads one argument.
/// Pure.
pub fn validate(input: &str) -> Result<String, String> {
  let link = input.trim();
  if link.is_empty() {
    return Err("Type a link, such as https://example.com or myapp://path.".to_string());
  }
  if link.len() > MAX_BYTES {
    return Err(format!("The link is longer than {MAX_BYTES} bytes."));
  }
  if link.chars().any(|c| c.is_whitespace() || c.is_control()) {
    return Err("A link cannot contain spaces or line breaks. Encode a space as %20.".to_string());
  }
  let parsed = url::Url::parse(link).map_err(|_| {
    format!("{link} is not a link. Start it with a scheme, such as https:// or myapp://.")
  })?;
  if parsed.cannot_be_a_base() && parsed.path().is_empty() {
    return Err(format!("{link} has a scheme and nothing after it."));
  }
  Ok(link.to_string())
}

/// The device command for a checked link. Pure.
pub fn args(link: &str) -> Vec<String> {
  [
    "am",
    "start",
    "-a",
    "android.intent.action.VIEW",
    "-d",
    link,
  ]
  .iter()
  .map(ToString::to_string)
  .collect()
}

/// What the `am start` reply means. Pure.
pub fn outcome(reply: &str) -> Result<(), String> {
  let Some(error) = reply
    .lines()
    .map(str::trim)
    .find(|line| line.starts_with("Error"))
  else {
    return Ok(());
  };
  if error.contains("unable to resolve Intent") {
    return Err("No app on the device opens this link.".to_string());
  }
  Err(error.to_string())
}

/// Open a checked link on the device.
pub async fn open(adb: &Adb, serial: &Serial, link: &str) -> Result<(), String> {
  let captured = shell::run(adb, serial, &args(link), Quoting::Quoted, TIMEOUT)
    .await
    .map_err(String::from)?;
  outcome(&captured.combined_text())
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn web_links_and_deep_links_pass_as_they_are() {
    for link in [
      "https://example.com",
      "https://example.com/a?b=1&c=2#top",
      "myapp://product/42",
      "geo:37.7749,-122.4194",
      "tel:+15550100",
      "market://details?id=com.example",
      "intent://scan/#Intent;scheme=zxing;package=com.example;end",
    ] {
      assert_eq!(validate(link).as_deref(), Ok(link), "{link}");
    }
    assert_eq!(
      validate("  https://example.com  ").as_deref(),
      Ok("https://example.com")
    );
  }

  #[test]
  fn text_that_is_not_one_link_is_refused() {
    for bad in [
      "",
      "   ",
      "example.com",
      "/sdcard/a.png",
      "https://example.com/a b",
      "https://example.com\nam force-stop x",
      "-n com.example/.Main",
      "javascript",
      "myapp:",
    ] {
      assert!(validate(bad).is_err(), "{bad:?}");
    }
    assert!(validate(&format!("https://e.com/{}", "a".repeat(MAX_BYTES))).is_err());
  }

  #[test]
  fn the_link_is_one_argument_of_am_start() {
    let args = args("https://example.com/a?b=1&c=2");
    assert_eq!(
      args,
      [
        "am",
        "start",
        "-a",
        "android.intent.action.VIEW",
        "-d",
        "https://example.com/a?b=1&c=2"
      ]
    );
    let line = shell::command_line(&args, Quoting::Quoted);
    assert!(line.ends_with("'https://example.com/a?b=1&c=2'"), "{line}");
  }

  #[test]
  fn the_reply_says_whether_an_app_took_the_link() {
    assert!(
      outcome("Starting: Intent { act=android.intent.action.VIEW dat=https://example.com/... }")
        .is_ok()
    );
    assert_eq!(
      outcome(
        "Starting: Intent { act=android.intent.action.VIEW dat=nosuchscheme://x/... }\nError: Activity not started, unable to resolve Intent { act=android.intent.action.VIEW dat=nosuchscheme://x/... flg=0x10000000 }"
      ),
      Err("No app on the device opens this link.".to_string())
    );
    assert!(outcome("Error: Activity class does not exist.").is_err());
  }
}
