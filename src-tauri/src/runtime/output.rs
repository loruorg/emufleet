//! The emulator's own output, one log file for each device.
//!
//! The emulator writes its reason for a failed start (a locked AVD, a bad
//! image, a denied hypervisor, a full disk) to stdout and stderr and then
//! exits. That text was discarded, so every such failure looked like a boot
//! that never finished. Now both streams go to one file for each device. The
//! file is opened by this process and handed to the emulator, so the emulator
//! keeps writing to it if this app quits or crashes.
//!
//! Each start moves the last file to `<name>.prev.log`. A file that grows past
//! [`MAX_LOG_BYTES`] keeps only its last [`KEEP_ON_TRIM_BYTES`].

use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

/// A log file larger than this is cut down to its tail.
pub const MAX_LOG_BYTES: u64 = 4 * 1024 * 1024;
/// What a trim keeps.
pub const KEEP_ON_TRIM_BYTES: u64 = 512 * 1024;
/// How much of the end of a log is read to find the last error lines.
const TAIL_BYTES: u64 = 64 * 1024;
/// The most error lines an error message carries.
const MAX_ERROR_LINES: usize = 6;
/// The longest line an error message carries, in characters.
const MAX_LINE_CHARS: usize = 300;

/// The directory of the emulator logs.
pub fn log_dir() -> PathBuf {
  crate::paths::config_dir().join("emulator-logs")
}

/// The log of a device's own emulator.
pub fn device_log(device_id: &str) -> PathBuf {
  log_dir().join(format!("{device_id}.log"))
}

/// The log of one extra fan-out instance of a device.
pub fn instance_log(device_id: &str, index: u16) -> PathBuf {
  log_dir().join(format!("{device_id}.{index}.log"))
}

/// The file the previous start wrote.
pub fn previous_log(path: &Path) -> PathBuf {
  path.with_extension("prev.log")
}

/// Rotate the log and open a new one for a start. The emulator gets the file
/// for both stdout and stderr.
pub fn open_for_launch(path: &Path) -> io::Result<File> {
  if let Some(parent) = path.parent() {
    fs::create_dir_all(parent)?;
  }
  if path.exists() {
    fs::rename(path, previous_log(path))?;
  }
  let mut file = OpenOptions::new().create(true).append(true).open(path)?;
  writeln!(
    file,
    "EmuFleet: emulator started at {}",
    chrono::Utc::now().to_rfc3339()
  )?;
  Ok(file)
}

/// Cut a log that grew past [`MAX_LOG_BYTES`] down to its tail. The emulator
/// opened the file in append mode, so its next write goes to the new end.
pub fn trim_if_large(path: &Path) -> io::Result<bool> {
  let Ok(metadata) = fs::metadata(path) else {
    return Ok(false);
  };
  if metadata.len() <= MAX_LOG_BYTES {
    return Ok(false);
  }
  let tail = read_tail(path, KEEP_ON_TRIM_BYTES)?;
  let mut file = OpenOptions::new().write(true).open(path)?;
  file.set_len(0)?;
  file.seek(SeekFrom::Start(0))?;
  writeln!(
    file,
    "EmuFleet: earlier output was removed to limit the size."
  )?;
  file.write_all(&tail)?;
  Ok(true)
}

/// The end of a log as text, as much as a trim keeps. `None` when there is no
/// log.
pub fn tail(path: &Path) -> Option<String> {
  let tail = read_tail(path, KEEP_ON_TRIM_BYTES).ok()?;
  Some(String::from_utf8_lossy(&tail).into_owned())
}

/// The last `bytes` of a file.
fn read_tail(path: &Path, bytes: u64) -> io::Result<Vec<u8>> {
  let mut file = File::open(path)?;
  let len = file.metadata()?.len();
  file.seek(SeekFrom::Start(len.saturating_sub(bytes)))?;
  let mut tail = Vec::new();
  file.read_to_end(&mut tail)?;
  Ok(tail)
}

/// The last error lines of a log, or its last lines when none says error.
pub fn last_error_lines(path: &Path) -> Vec<String> {
  match read_tail(path, TAIL_BYTES) {
    Ok(tail) => error_lines(&String::from_utf8_lossy(&tail)),
    Err(_) => Vec::new(),
  }
}

/// Pick the lines that explain a failure. Pure.
///
/// The emulator marks its own errors with `ERROR` or `FATAL` and a `|`
/// column; qemu and the guest kernel use `error:` and `panic`. The marker and
/// the column are removed. When no line has a marker, the last lines are
/// used, because the last thing the emulator said is the best clue there is.
pub fn error_lines(text: &str) -> Vec<String> {
  let lines: Vec<&str> = text
    .lines()
    .map(str::trim)
    .filter(|line| !line.is_empty() && !line.starts_with("EmuFleet:"))
    .collect();
  let marked: Vec<&str> = lines
    .iter()
    .copied()
    .filter(|line| is_error_line(line))
    .collect();
  let chosen = if marked.is_empty() { &lines } else { &marked };
  let start = chosen.len().saturating_sub(MAX_ERROR_LINES);
  chosen[start..].iter().map(|line| clean(line)).collect()
}

fn is_error_line(line: &str) -> bool {
  let lower = line.to_ascii_lowercase();
  lower.starts_with("error")
    || lower.starts_with("fatal")
    || lower.starts_with("panic")
    || lower.contains("error:")
    || lower.contains("| error")
    || lower.contains("fatal:")
}

/// Remove the emulator's level column (`ERROR    | text` becomes `text`) and
/// limit the length.
fn clean(line: &str) -> String {
  let text = match line.split_once('|') {
    Some((level, rest))
      if matches!(
        level.trim().to_ascii_uppercase().as_str(),
        "ERROR" | "FATAL" | "WARNING" | "INFO" | "PANIC"
      ) =>
    {
      rest.trim()
    }
    _ => line,
  };
  text.chars().take(MAX_LINE_CHARS).collect()
}

/// The text shown when an emulator exits on its own. Pure.
pub fn exit_message(code: Option<i32>, lines: &[String]) -> String {
  let head = match code {
    Some(code) => format!("The emulator stopped with exit code {code}."),
    None => "The emulator was stopped by a signal.".to_string(),
  };
  if lines.is_empty() {
    format!("{head} It wrote no output.")
  } else {
    format!("{head}\n{}", lines.join("\n"))
  }
}

#[cfg(test)]
mod tests {
  use super::{error_lines, exit_message, open_for_launch, previous_log, trim_if_large};

  #[test]
  fn emulator_errors_are_picked_and_their_column_removed() {
    let text = "\
INFO    | Android emulator version 36.2.12.0
INFO    | Storing crashdata in: /tmp/crash
ERROR   | Running multiple emulators with the same AVD is an experimental feature.
ERROR   | Please use -read-only flag to enable this feature.
INFO    | Shutting down
";
    assert_eq!(
      error_lines(text),
      vec![
        "Running multiple emulators with the same AVD is an experimental feature.",
        "Please use -read-only flag to enable this feature.",
      ]
    );
  }

  #[test]
  fn with_no_marked_line_the_last_lines_are_used() {
    let text = "EmuFleet: emulator started at x\none\ntwo\nthree\n";
    assert_eq!(error_lines(text), vec!["one", "two", "three"]);
  }

  #[test]
  fn only_the_last_six_error_lines_are_kept() {
    let text: String = (0..10).map(|n| format!("ERROR | line {n}\n")).collect();
    let picked = error_lines(&text);
    assert_eq!(picked.len(), 6);
    assert_eq!(picked[0], "line 4");
    assert_eq!(picked[5], "line 9");
  }

  #[test]
  fn the_exit_message_names_the_code_and_the_lines() {
    assert_eq!(
      exit_message(Some(1), &["bad image".to_string()]),
      "The emulator stopped with exit code 1.\nbad image"
    );
    assert_eq!(
      exit_message(None, &[]),
      "The emulator was stopped by a signal. It wrote no output."
    );
  }

  #[test]
  fn a_launch_moves_the_last_log_aside() {
    let dir = tempfile::TempDir::new().expect("tempdir");
    let path = dir.path().join("logs").join("a.log");
    drop(open_for_launch(&path).expect("first"));
    std::fs::write(&path, "first run\n").expect("write");
    drop(open_for_launch(&path).expect("second"));
    assert_eq!(
      std::fs::read_to_string(previous_log(&path)).expect("previous"),
      "first run\n"
    );
    assert!(
      std::fs::read_to_string(&path)
        .expect("current")
        .starts_with("EmuFleet: emulator started")
    );
  }

  #[test]
  fn a_large_log_keeps_only_its_tail() {
    let dir = tempfile::TempDir::new().expect("tempdir");
    let path = dir.path().join("a.log");
    let mut body = vec![b'x'; (super::MAX_LOG_BYTES + 10) as usize];
    body.extend_from_slice(b"\nERROR | the last line\n");
    std::fs::write(&path, &body).expect("write");
    assert!(trim_if_large(&path).expect("trim"));
    let len = std::fs::metadata(&path).expect("meta").len();
    assert!(len <= super::KEEP_ON_TRIM_BYTES + 100, "{len}");
    assert_eq!(
      super::last_error_lines(&path),
      vec!["the last line".to_string()]
    );
    assert!(!trim_if_large(&path).expect("second trim"));
  }
}
