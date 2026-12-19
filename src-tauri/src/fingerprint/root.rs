use crate::runtime::proc::{self, Captured, hidden_command};
use std::io::{Read, Write};
use std::path::Path;
use std::process::Stdio;
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

pub fn image_is_adb_rootable(tag: &str) -> bool {
  matches!(tag, "default" | "google_apis" | "aosp_atd" | "google_atd")
}

pub fn ramdisk_rel_path(api: u8, tag: &str, abi: &str) -> String {
  format!("system-images/android-{api}/{tag}/{abi}/ramdisk.img")
}

pub fn needs_fakebootimg(api: u8) -> bool {
  api >= 34
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RootAvdInvocation {
  pub program: String,
  pub cwd: String,
  pub args: Vec<String>,
  pub envs: Vec<(String, String)>,
  pub stdin: String,
}

pub fn plan_rootavd(
  rootavd_dir: &str,
  sdk_dir: &str,
  api: u8,
  tag: &str,
  abi: &str,
  serial: &str,
) -> RootAvdInvocation {
  let mut args = vec![ramdisk_rel_path(api, tag, abi)];
  if needs_fakebootimg(api) {
    args.push("FAKEBOOTIMG".to_string());
  }
  RootAvdInvocation {
    program: format!("{rootavd_dir}/rootAVD.sh"),
    cwd: rootavd_dir.to_string(),
    args,
    envs: vec![
      ("ANDROID_SDK_ROOT".to_string(), sdk_dir.to_string()),
      ("ANDROID_HOME".to_string(), sdk_dir.to_string()),
      ("ANDROID_SERIAL".to_string(), serial.to_string()),
    ],
    stdin: "1\n".to_string(),
  }
}

/// Longest one `adb` step of the rooting flow may take. These used to be
/// unbounded `.output()` calls; an install or a `shell` against a wedged
/// transport hung the whole flow with nothing able to end it.
const ADB_STEP_TIMEOUT: Duration = Duration::from_secs(300);

/// Longest the whole `rootAVD.sh` run may take.
///
/// rootAVD patches the shared ramdisk and reboots the AVD, so a successful run
/// is minutes; this is a ceiling on one that never ends. It needs one, because
/// the script's own reboot-and-wait step shells out to `adb wait-for-device`,
/// which has no deadline of its own — this SDK's `adb --help` (1.0.41 /
/// 36.0.0-13206524) documents `wait-for[-TRANSPORT]-STATE` with no timeout
/// option — so against an AVD that never re-attaches nothing else would ever
/// end the call.
///
/// The `FAKEBOOTIMG` branch has had a 90-second prompt deadline and a
/// 180-second completion deadline since it was written; this branch waited
/// with `wait_with_output()`, which waits forever. That branch is the one
/// taken for every device below API 34.
const ROOTAVD_TIMEOUT: Duration = Duration::from_secs(900);

fn adb(executable: &Path, serial: &str, args: &[&str]) -> Result<Captured, String> {
  let mut command = hidden_command(executable);
  command.arg("-s").arg(serial).args(args);
  proc::capture(command, ADB_STEP_TIMEOUT).map_err(|error| format!("run adb: {error}"))
}

fn require_adb(
  executable: &Path,
  serial: &str,
  args: &[&str],
  operation: &str,
) -> Result<String, String> {
  let captured = adb(executable, serial, args)?;
  let text = captured.combined_text();
  if captured.success() {
    Ok(text)
  } else {
    Err(format!("{operation} failed: {}", text.trim()))
  }
}

fn drain<R: Read + Send + 'static>(
  mut reader: R,
  sender: mpsc::Sender<Vec<u8>>,
) -> thread::JoinHandle<()> {
  thread::spawn(move || {
    let mut buffer = [0_u8; 4096];
    loop {
      match reader.read(&mut buffer) {
        Ok(0) | Err(_) => break,
        Ok(size) => {
          if sender.send(buffer[..size].to_vec()).is_err() {
            break;
          }
        }
      }
    }
  })
}

fn execute_fakeboot(inv: &RootAvdInvocation, adb_path: &Path) -> Result<String, String> {
  let serial = inv
    .envs
    .iter()
    .find(|(key, _)| key == "ANDROID_SERIAL")
    .map(|(_, value)| value.as_str())
    .ok_or("rootAVD invocation is missing ANDROID_SERIAL")?;
  let sdk = inv
    .envs
    .iter()
    .find(|(key, _)| key == "ANDROID_SDK_ROOT")
    .map(|(_, value)| value.as_str())
    .ok_or("rootAVD invocation is missing ANDROID_SDK_ROOT")?;
  let magisk = Path::new(&inv.cwd).join("Magisk.zip");
  if !magisk.is_file() {
    return Err(format!(
      "pinned Magisk APK is missing at {}",
      magisk.display()
    ));
  }
  let magisk_apk = Path::new(&inv.cwd).join("Magisk.apk");
  std::fs::copy(&magisk, &magisk_apk).map_err(|error| format!("prepare Magisk APK: {error}"))?;

  let install = {
    let mut command = hidden_command(adb_path);
    command
      .arg("-s")
      .arg(serial)
      .args(["install", "-r", "-d"])
      .arg(&magisk_apk);
    proc::capture(command, ADB_STEP_TIMEOUT)
      .map_err(|error| format!("install Magisk APK: {error}"))?
  };
  if !install.success() {
    return Err(format!(
      "install Magisk APK failed: {}",
      install.combined_text().trim()
    ));
  }
  require_adb(
    adb_path,
    serial,
    &[
      "shell",
      "rm -f /sdcard/Download/fakeboot.img /sdcard/Download/magisk_patched*",
    ],
    "clear stale fake-boot artifacts",
  )?;

  let current_path = std::env::var("PATH").unwrap_or_default();
  let tool_path = format!("{sdk}/platform-tools:{current_path}");
  let mut child = hidden_command("script")
    .args(["-q", "/dev/null", &inv.program])
    .args(&inv.args)
    .current_dir(&inv.cwd)
    .envs(inv.envs.iter().cloned())
    .env("PATH", tool_path)
    .stdin(Stdio::piped())
    .stdout(Stdio::piped())
    .stderr(Stdio::piped())
    .spawn()
    .map_err(|error| format!("spawn rootAVD: {error}"))?;

  let stdout = child.stdout.take().ok_or("capture rootAVD stdout")?;
  let stderr = child.stderr.take().ok_or("capture rootAVD stderr")?;
  let (sender, receiver) = mpsc::channel();
  let stdout_thread = drain(stdout, sender.clone());
  let stderr_thread = drain(stderr, sender.clone());
  drop(sender);

  let prompt = "Install/Patch /sdcard/Download/fakeboot.img and hit Enter when done(max. 60s)";
  let mut transcript = String::new();
  let prompt_deadline = Instant::now() + Duration::from_secs(90);
  while !transcript.contains(prompt) {
    if let Some(status) = child
      .try_wait()
      .map_err(|error| format!("poll rootAVD: {error}"))?
    {
      while let Ok(chunk) = receiver.try_recv() {
        transcript.push_str(&String::from_utf8_lossy(&chunk));
      }
      return Err(format!(
        "rootAVD exited before the fake-boot prompt with {status}: {}",
        transcript.trim()
      ));
    }
    if Instant::now() >= prompt_deadline {
      let _ = child.kill();
      let _ = child.wait();
      return Err(format!(
        "rootAVD did not reach the fake-boot prompt: {}",
        transcript.trim()
      ));
    }
    if let Ok(chunk) = receiver.recv_timeout(Duration::from_millis(250)) {
      transcript.push_str(&String::from_utf8_lossy(&chunk));
    }
  }

  let patch = r#"set -e; W=/data/data/com.android.shell/Magisk; cd "$W"; cp -f magisk magiskboot magiskinit init-ld stub.apk assets/; cd assets; chmod 755 magisk magiskboot magiskinit init-ld boot_patch.sh util_functions.sh; KEEPVERITY=true KEEPFORCEENCRYPT=true PATCHVBMETAFLAG=false RECOVERYMODE=false BOOTMODE=true sh ./boot_patch.sh /sdcard/Download/fakeboot.img; test -s new-boot.img; mv -f new-boot.img /sdcard/Download/magisk_patched-30700_emufleet.img"#;
  let patch_output = require_adb(
    adb_path,
    serial,
    &["shell", patch],
    "patch fake boot image with Magisk",
  )?;
  transcript.push_str(&patch_output);
  child
    .stdin
    .take()
    .ok_or("open rootAVD stdin")?
    .write_all(b"\n")
    .map_err(|error| format!("resume rootAVD: {error}"))?;

  let completion_deadline = Instant::now() + Duration::from_secs(180);
  let status = loop {
    while let Ok(chunk) = receiver.try_recv() {
      transcript.push_str(&String::from_utf8_lossy(&chunk));
    }
    if let Some(status) = child
      .try_wait()
      .map_err(|error| format!("poll rootAVD: {error}"))?
    {
      break status;
    }
    if Instant::now() >= completion_deadline {
      let _ = child.kill();
      let _ = child.wait();
      return Err(format!(
        "rootAVD did not finish after patching: {}",
        transcript.trim()
      ));
    }
    thread::sleep(Duration::from_millis(250));
  };
  let _ = stdout_thread.join();
  let _ = stderr_thread.join();
  while let Ok(chunk) = receiver.try_recv() {
    transcript.push_str(&String::from_utf8_lossy(&chunk));
  }
  if status.success() {
    Ok(transcript)
  } else {
    Err(format!(
      "rootAVD exited with {status}: {}",
      transcript.trim()
    ))
  }
}

pub fn execute_rootavd(inv: &RootAvdInvocation, adb_path: &Path) -> Result<String, String> {
  if inv.args.iter().any(|argument| argument == "FAKEBOOTIMG") {
    return execute_fakeboot(inv, adb_path);
  }
  execute_plain(inv, ROOTAVD_TIMEOUT)
}

/// The non-`FAKEBOOTIMG` branch, with its deadline injected so it can be
/// tested against a script that never exits.
///
/// The pipes are drained by their own threads while the wait runs, exactly as
/// [`execute_fakeboot`] does. Polling `try_wait` without draining would let a
/// chatty script fill a 64 KiB pipe buffer and block, turning ordinary output
/// into a timeout.
fn execute_plain(inv: &RootAvdInvocation, timeout: Duration) -> Result<String, String> {
  let mut child = hidden_command("sh")
    .arg(&inv.program)
    .args(&inv.args)
    .current_dir(&inv.cwd)
    .envs(inv.envs.iter().cloned())
    .stdin(Stdio::piped())
    .stdout(Stdio::piped())
    .stderr(Stdio::piped())
    .spawn()
    .map_err(|error| format!("spawn rootAVD: {error}"))?;
  if let Some(mut stdin) = child.stdin.take() {
    // A child that exits before it reads its input closes the pipe. Its exit
    // status and output then say why; a broken pipe here would hide them.
    match stdin.write_all(inv.stdin.as_bytes()) {
      Err(error) if error.kind() != std::io::ErrorKind::BrokenPipe => {
        return Err(format!("drive rootAVD: {error}"));
      }
      _ => {}
    }
    // Dropped here, which closes the pipe: the script sees EOF rather than
    // waiting on a menu answer that will never come.
  }

  let stdout = child.stdout.take().ok_or("capture rootAVD stdout")?;
  let stderr = child.stderr.take().ok_or("capture rootAVD stderr")?;
  let (sender, receiver) = mpsc::channel();
  let stdout_thread = drain(stdout, sender.clone());
  let stderr_thread = drain(stderr, sender);

  let mut transcript = String::new();
  let deadline = Instant::now() + timeout;
  let status = loop {
    while let Ok(chunk) = receiver.try_recv() {
      transcript.push_str(&String::from_utf8_lossy(&chunk));
    }
    if let Some(status) = child
      .try_wait()
      .map_err(|error| format!("poll rootAVD: {error}"))?
    {
      break status;
    }
    if Instant::now() >= deadline {
      proc::kill_and_reap(&mut child);
      // The reader threads are deliberately **not** joined here. `rootAVD.sh`
      // spawns children of its own — `adb`, which leaves a server behind — and
      // they inherit these pipes, so killing the script does not necessarily
      // close them and a join would wait for the grandchildren instead. Give
      // whatever is already in flight a short grace, then leave the threads to
      // end on their own: each holds only a `Sender`, so the next read after
      // this `Receiver` drops ends it.
      let grace = Instant::now() + Duration::from_millis(500);
      while Instant::now() < grace {
        match receiver.recv_timeout(Duration::from_millis(50)) {
          Ok(chunk) => transcript.push_str(&String::from_utf8_lossy(&chunk)),
          Err(mpsc::RecvTimeoutError::Timeout) => {}
          Err(mpsc::RecvTimeoutError::Disconnected) => break,
        }
      }
      return Err(format!(
        "rootAVD did not finish within {} seconds: {}",
        timeout.as_secs(),
        transcript.trim()
      ));
    }
    thread::sleep(Duration::from_millis(250));
  };

  let _ = stdout_thread.join();
  let _ = stderr_thread.join();
  while let Ok(chunk) = receiver.try_recv() {
    transcript.push_str(&String::from_utf8_lossy(&chunk));
  }
  if status.success() {
    Ok(transcript)
  } else {
    Err(format!(
      "rootAVD exited with {status}: {}",
      transcript.trim()
    ))
  }
}

pub fn verify_root(adb_path: &Path, serial: &str) -> bool {
  let read = |command: &str| {
    adb(adb_path, serial, &["shell", command])
      .ok()
      .filter(Captured::success)
      .map(|captured| captured.combined_text())
  };
  let magisk =
    read("/debug_ramdisk/magisk -V").is_some_and(|output| output.trim().parse::<u32>().is_ok());
  let root = read("/system/xbin/su 0 id")
    .or_else(|| read("PATH=/debug_ramdisk:$PATH su -c id"))
    .is_some_and(|output| output.contains("uid=0"));
  magisk && root
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn rootable_tags() {
    assert!(image_is_adb_rootable("google_apis"));
    assert!(image_is_adb_rootable("default"));
    assert!(!image_is_adb_rootable("google_apis_playstore"));
  }

  #[test]
  fn ramdisk_path_matches_image_layout() {
    assert_eq!(
      ramdisk_rel_path(34, "google_apis", "arm64-v8a"),
      "system-images/android-34/google_apis/arm64-v8a/ramdisk.img"
    );
  }

  #[test]
  fn fakebootimg_gate_on_api_34() {
    assert!(!needs_fakebootimg(33));
    assert!(needs_fakebootimg(34));
    assert!(needs_fakebootimg(36));
  }

  #[test]
  fn invocation_has_serial_env_and_fakebootimg_for_new_api() {
    let inv = plan_rootavd(
      "/root/rootAVD",
      "/sdk",
      34,
      "google_apis",
      "arm64-v8a",
      "emulator-5554",
    );
    assert!(inv.program.ends_with("rootAVD.sh"));
    assert_eq!(inv.cwd, "/root/rootAVD");
    assert!(
      inv
        .args
        .iter()
        .any(|argument| argument.contains("ramdisk.img"))
    );
    assert!(inv.args.contains(&"FAKEBOOTIMG".to_string()));
    assert!(
      inv
        .envs
        .iter()
        .any(|(key, value)| key == "ANDROID_SERIAL" && value == "emulator-5554")
    );
    assert_eq!(inv.stdin, "1\n");
  }

  #[test]
  fn invocation_omits_fakebootimg_for_old_api() {
    let inv = plan_rootavd("/r", "/sdk", 33, "default", "arm64-v8a", "emulator-5554");
    assert!(!inv.args.contains(&"FAKEBOOTIMG".to_string()));
  }

  /// A stand-in for `rootAVD.sh`.
  #[cfg(unix)]
  fn stub_rootavd(dir: &Path, script: &str) -> RootAvdInvocation {
    let path = dir.join("rootAVD.sh");
    std::fs::write(&path, format!("#!/bin/sh\n{script}\n")).expect("write stub");
    RootAvdInvocation {
      program: path.to_string_lossy().to_string(),
      cwd: dir.to_string_lossy().to_string(),
      args: vec!["system-images/android-33/default/arm64-v8a/ramdisk.img".to_string()],
      envs: Vec::new(),
      stdin: "1\n".to_string(),
    }
  }

  /// The non-`FAKEBOOTIMG` branch — the one every device below API 34 takes —
  /// waited on `rootAVD.sh` with `wait_with_output()`, which waits forever.
  /// rootAVD's own reboot step shells out to `adb wait-for-device`, which has
  /// no deadline of its own, so an AVD that never re-attached left the call
  /// with nothing able to end it. It has to give up and reap the child now.
  #[cfg(unix)]
  #[test]
  fn a_rootavd_run_that_never_finishes_is_killed_at_its_deadline() {
    let dir = tempfile::TempDir::new().expect("tempdir");
    let inv = stub_rootavd(dir.path(), "echo starting\nsleep 30");

    let started = Instant::now();
    let error = execute_plain(&inv, Duration::from_millis(300)).expect_err("must give up");
    assert!(
      error.contains("did not finish within"),
      "the message should name the deadline: {error}"
    );
    assert!(
      error.contains("starting"),
      "the transcript so far should survive: {error}"
    );
    assert!(
      started.elapsed() < Duration::from_secs(5),
      "the caller waited {:?}",
      started.elapsed()
    );
  }

  /// The deadline must not cost the ordinary path anything: a run that ends on
  /// its own still comes back with both streams.
  #[cfg(unix)]
  #[test]
  fn a_rootavd_run_that_finishes_returns_its_whole_transcript() {
    let dir = tempfile::TempDir::new().expect("tempdir");
    let inv = stub_rootavd(dir.path(), "echo out\necho err >&2\nexit 0");

    let transcript = execute_plain(&inv, Duration::from_secs(30)).expect("finished");
    assert!(transcript.contains("out"), "{transcript}");
    assert!(transcript.contains("err"), "{transcript}");
  }

  /// And a failing run is still an error carrying what the script printed.
  #[cfg(unix)]
  #[test]
  fn a_failing_rootavd_run_reports_its_exit_and_its_output() {
    let dir = tempfile::TempDir::new().expect("tempdir");
    let inv = stub_rootavd(dir.path(), "echo boom >&2\nexit 3");

    let error = execute_plain(&inv, Duration::from_secs(30)).expect_err("non-zero exit");
    assert!(error.contains("boom"), "{error}");
  }

  /// The deadline only helps if every wait goes through one. `wait_with_output`
  /// and `.output()` are the two calls that wait with no bound at all, and this
  /// module is reached from a Tauri command.
  #[test]
  fn nothing_in_this_module_waits_on_a_child_without_a_deadline() {
    // Only the code above this test module, and only real code: the assertions
    // below name the very calls they forbid, and the comments above explain why
    // they were removed, so both would otherwise match.
    let production = include_str!("root.rs")
      .split("\n#[cfg(test)]\nmod tests")
      .next()
      .expect("the file has a body");
    for call in [".output()", "wait_with_output()"] {
      let offending: Vec<&str> = production
        .lines()
        .filter(|line| !line.trim_start().starts_with("//"))
        .filter(|line| line.contains(call))
        .collect();
      assert!(
        offending.is_empty(),
        "{call} waits with no bound; use crate::runtime::proc or a deadline loop: \
         {offending:?}"
      );
    }
  }
}
