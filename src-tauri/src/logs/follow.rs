//! Follow a package across process restarts.
//!
//! A package filter is resolved to process ids when it is set. When the app
//! crashes and starts again, or is started for the first time, it gets a new
//! pid that the filter does not know. The system server logs each process
//! start:
//!
//! ```text
//! 11-15 10:02:11.482   612   640 I ActivityManager: Start proc 8123:com.example.app/u0a190 for next-top-activity {com.example.app/com.example.app.MainActivity}
//! ```
//!
//! [`started_process`] reads that line, and the session adds the new pid to the
//! filter of a followed package. The old pids stay, so earlier lines of the
//! app stay in view.

use super::logcat::LogRecord;

/// The pid and process name of an `ActivityManager: Start proc` line. Pure.
pub fn started_process(record: &LogRecord) -> Option<(u32, &str)> {
  if record.tag.as_deref() != Some("ActivityManager") {
    return None;
  }
  let rest = record.message.strip_prefix("Start proc ")?;
  let (pid, rest) = rest.split_once(':')?;
  let pid = pid.trim().parse::<u32>().ok()?;
  let name = rest.split(['/', ' ']).next()?;
  (!name.is_empty()).then_some((pid, name))
}

/// True when a process name belongs to a package: the package itself, or one
/// of its named processes (`com.example.app:remote`).
pub fn process_of(name: &str, package: &str) -> bool {
  name == package
    || name
      .strip_prefix(package)
      .is_some_and(|rest| rest.starts_with(':'))
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::adb::stream::StreamLine;

  fn record(text: &str) -> LogRecord {
    LogRecord::parse(
      0,
      &StreamLine {
        text: text.to_string(),
        truncated: false,
      },
    )
  }

  #[test]
  fn a_start_proc_line_names_the_pid_and_the_process() {
    let line = record(
      "11-15 10:02:11.482   612   640 I ActivityManager: Start proc \
       8123:com.example.app/u0a190 for next-top-activity \
       {com.example.app/com.example.app.MainActivity}",
    );
    assert_eq!(started_process(&line), Some((8123, "com.example.app")));
  }

  #[test]
  fn a_named_process_keeps_its_suffix() {
    let line = record(
      "11-15 10:02:11.482   612   640 I ActivityManager: Start proc \
       8124:com.example.app:remote/u0a190 for service {com.example.app/.Sync}",
    );
    let (pid, name) = started_process(&line).expect("parsed");
    assert_eq!(pid, 8124);
    assert!(process_of(name, "com.example.app"));
  }

  #[test]
  fn other_lines_are_not_process_starts() {
    for text in [
      "11-15 10:02:11.482   612   640 I ActivityManager: Killing 8123:com.example.app/u0a190",
      "11-15 10:02:11.482   612   640 I MyTag: Start proc 1:com.fake/u0 for x",
      "11-15 10:02:11.482   612   640 I ActivityManager: Start proc x:com.a/u0 for y",
      "--------- beginning of main",
    ] {
      assert_eq!(started_process(&record(text)), None, "{text}");
    }
  }

  #[test]
  fn a_longer_package_name_is_not_the_same_package() {
    assert!(process_of("com.example.app", "com.example.app"));
    assert!(!process_of("com.example.application", "com.example.app"));
    assert!(!process_of("com.example", "com.example.app"));
  }
}
