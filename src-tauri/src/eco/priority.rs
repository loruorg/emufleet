//! The process priority of an emulator, lowered and restored.
//!
//! A lower priority has to come back without root, which rules out `nice`: a
//! user can raise the nice value of a process but not lower it again, on
//! Linux and on macOS. So each OS gets a policy that it lets a user undo:
//!
//! - macOS: `taskpolicy -b -p <pid>` puts the process in the Darwin
//!   background band (lowest CPU priority, throttled disk, efficiency cores on
//!   Apple silicon), and `taskpolicy -B -p <pid>` takes it out.
//! - Linux: `chrt --batch --all-tasks --pid 0 <pid>` moves every thread to
//!   `SCHED_BATCH`, which the scheduler treats as CPU bound and never lets
//!   preempt an interactive task, and `chrt --other` moves them back. An
//!   unprivileged user may switch between the two (sched(7)).
//! - Windows: the priority class goes to `BelowNormal` and back to `Normal`,
//!   through PowerShell, because this crate forbids `unsafe` and so cannot
//!   call `SetPriorityClass` itself.
//!
//! The process is the QEMU process, read from `hardware-qemu.ini.lock` in
//! the AVD folder: on Windows `emulator.exe` starts QEMU as a child, so the
//! child handle this app holds is not the one to change.

use super::Level;
use crate::runtime::proc;
use std::path::Path;
use std::time::Duration;

/// Longest one change may take. PowerShell can take a second to start.
const CHANGE_TIMEOUT: Duration = Duration::from_secs(15);

/// The lock the emulator holds on its AVD, with its process id.
const LOCK: &str = "hardware-qemu.ini.lock";

/// The program and arguments that put `pid` at `level` on this OS. Pure.
pub fn command_for(level: Level, pid: u32) -> (String, Vec<String>) {
  let pid = pid.to_string();
  if cfg!(target_os = "macos") {
    let flag = match level {
      Level::Background => "-b",
      Level::Normal => "-B",
    };
    (
      "taskpolicy".to_string(),
      vec![flag.to_string(), "-p".to_string(), pid],
    )
  } else if cfg!(windows) {
    let class = match level {
      Level::Background => "BelowNormal",
      Level::Normal => "Normal",
    };
    (
      "powershell".to_string(),
      vec![
        "-NoProfile".to_string(),
        "-NonInteractive".to_string(),
        "-Command".to_string(),
        format!("(Get-Process -Id {pid}).PriorityClass = '{class}'"),
      ],
    )
  } else {
    let policy = match level {
      Level::Background => "--batch",
      Level::Normal => "--other",
    };
    (
      "chrt".to_string(),
      vec![
        policy.to_string(),
        "--all-tasks".to_string(),
        "--pid".to_string(),
        "0".to_string(),
        pid,
      ],
    )
  }
}

/// Tries for one change. `chrt --all-tasks` fails when a thread of the
/// process exits while it walks them, so it tries again.
const TRIES: usize = 3;

/// Put process `pid` at `level`. Blocks while the OS tool runs.
pub fn apply(level: Level, pid: u32) -> Result<(), String> {
  let (program, args) = command_for(level, pid);
  let mut last = String::new();
  for _ in 0..TRIES {
    let mut command = proc::hidden_command(&program);
    command.args(&args);
    let captured =
      proc::capture(command, CHANGE_TIMEOUT).map_err(|error| format!("{program}: {error}"))?;
    if captured.success() {
      return Ok(());
    }
    last = captured.combined_text();
  }
  Err(format!("{program} could not change process {pid}: {last}"))
}

/// The QEMU process that holds an AVD, from its lock. On macOS and Linux the
/// lock is a file with the process id; on Windows it is a folder with a `pid`
/// file in it.
pub fn qemu_pid(avd_dir: &Path) -> Option<u32> {
  let lock = avd_dir.join(LOCK);
  let body = if lock.is_dir() {
    std::fs::read(lock.join("pid")).ok()?
  } else {
    std::fs::read(&lock).ok()?
  };
  crate::avd::edit::parse_lock_pid(&body)
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn each_level_has_a_command_and_the_two_undo_each_other() {
    let (low, low_args) = command_for(Level::Background, 4242);
    let (normal, normal_args) = command_for(Level::Normal, 4242);
    assert_eq!(low, normal, "one tool for both ways");
    assert_ne!(low_args, normal_args);
    assert!(low_args.iter().any(|arg| arg.contains("4242")));
    assert!(normal_args.iter().any(|arg| arg.contains("4242")));
    if cfg!(target_os = "macos") {
      assert_eq!(low_args, ["-b", "-p", "4242"]);
      assert_eq!(normal_args, ["-B", "-p", "4242"]);
    }
  }

  #[test]
  fn the_pid_comes_from_the_lock_file_or_the_lock_folder() {
    let dir = tempfile::tempdir().expect("temp");
    assert_eq!(qemu_pid(dir.path()), None, "no lock, no process");

    std::fs::write(dir.path().join(LOCK), b"22368\0").expect("file lock");
    assert_eq!(qemu_pid(dir.path()), Some(22368));

    std::fs::remove_file(dir.path().join(LOCK)).expect("remove");
    std::fs::create_dir(dir.path().join(LOCK)).expect("folder lock");
    std::fs::write(dir.path().join(LOCK).join("pid"), b"981").expect("pid");
    assert_eq!(qemu_pid(dir.path()), Some(981));
  }

  /// Without root: a user may undo the change for a process of their own.
  #[test]
  fn a_child_process_can_go_down_and_back() {
    let mut child = if cfg!(windows) {
      std::process::Command::new("powershell")
        .args(["-NoProfile", "-Command", "Start-Sleep -Seconds 30"])
        .spawn()
    } else {
      std::process::Command::new("sleep").arg("30").spawn()
    }
    .expect("child");
    let lowered = apply(Level::Background, child.id());
    let restored = apply(Level::Normal, child.id());
    let _ = child.kill();
    let _ = child.wait();
    lowered.expect("lower");
    restored.expect("restore");
  }
}
