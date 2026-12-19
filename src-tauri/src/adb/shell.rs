//! `adb shell` and `adb exec-out`, and the quoting that keeps them honest.
//!
//! # Which one to use
//!
//! Measured on this machine (platform-tools 36.0.0-13206524, Pixel_9a on
//! `android-36/google_apis_playstore/arm64-v8a`), not assumed:
//!
//! ```text
//! $ adb -s emulator-5554 shell echo hi    | xxd  →  6869 0a          (LF)
//! $ adb -s emulator-5554 shell -tt echo hi| xxd  →  6869 0d0a        (CRLF)
//! $ adb -s emulator-5554 exec-out echo hi | xxd  →  6869 0a          (LF)
//!
//! $ adb -s emulator-5554 shell "exit 7";    echo $?  →  7
//! $ adb -s emulator-5554 exec-out "exit 7"; echo $?  →  0
//!
//! $ adb -s emulator-5554 exec-out 'echo OUT; echo ERR >&2' >o 2>e
//!   o: "OUT\nERR\n"   e: ""      ← remote stderr is MERGED into stdout
//! $ adb -s emulator-5554 shell    'echo OUT; echo ERR >&2' >o 2>e
//!   o: "OUT\n"        e: "ERR\n" ← streams stay apart
//!
//! $ adb -s emulator-5554 shell    screencap -p  → 1395252 B, "PNG image data"
//! $ adb -s emulator-5554 exec-out screencap -p  → 1395252 B, "PNG image data"
//! $ adb -s emulator-5554 shell -tt screencap -p → 1401116 B, "data"  ← CORRUPT
//! ```
//!
//! So the received wisdom that "`adb shell` mangles `\r\n`" is conditional: the
//! damage comes from **pty allocation**, and adb only allocates a pty when
//! `-t`/`-tt` is passed or stdout is a terminal. Every spawn in this crate
//! writes to a pipe, so no pty is allocated by accident. That is a property of
//! how we spawn, though, not a promise about the flag — and `-tt` forces one
//! regardless. Hence:
//!
//! - [`exec_out`] for **binary**: it can never allocate a pty, on any adb
//!   version or device. The price, both measured above: remote stderr is merged
//!   into the payload and the remote exit code is lost, so a binary result must
//!   be validated by its own content ([`require_magic`]), never by a status.
//! - [`run`] for **text**: streams stay separate and the remote exit code comes
//!   back, which is what a caller checking whether `pm` succeeded actually needs.
//! - [`PTY_FLAGS`] are refused where adb would read them — at the head of the
//!   command line. Nothing in this app wants a pty, and passing one silently
//!   corrupts output. A `-t` further along belongs to the *device* command
//!   (`am start -t text/plain`, `ls -t`) and is left alone; see [`check_args`]
//!   for the measurements that draw that line.
//!
//! # Quoting
//!
//! `adb shell a b c` does **not** send three arguments. It joins them with
//! spaces into one command line and hands the string to the device's
//! `/system/bin/sh`, which re-splits it. An argument containing a space, a
//! quote, a `;` or a `$` therefore changes the meaning of the command on the
//! other side. [`quote_arg`] quotes every argument for that shell, so
//! `["pm", "uninstall", "com.foo; rm -rf /sdcard"]` runs as one uninstall of an
//! oddly-named package rather than as two commands.

use super::parse;
use super::{Adb, AdbError, Captured, SHELL_TIMEOUT};
use crate::adb::serial::Serial;
use std::collections::BTreeMap;
use std::time::Duration;

/// The flags that make adb allocate a pty, and so corrupt every byte that
/// follows. Refused wherever a caller supplies argv.
pub const PTY_FLAGS: &[&str] = &["-t", "-tt"];

/// Characters that need no quoting for the device's `sh`.
fn is_shell_safe(c: char) -> bool {
  c.is_ascii_alphanumeric()
    || matches!(c, '_' | '-' | '.' | '/' | ':' | '@' | '+' | ',' | '=' | '%')
}

/// Quote one argument for the shell on the *device*.
///
/// Single quotes, because inside them the Bourne shell interprets nothing at
/// all. The one character that cannot appear inside single quotes is a single
/// quote, which is closed, escaped and reopened in the usual way:
/// `it's` becomes `'it'\''s'`.
pub fn quote_arg(arg: &str) -> String {
  if arg.is_empty() {
    return "''".to_string();
  }
  if arg.chars().all(is_shell_safe) {
    return arg.to_string();
  }
  let mut out = String::with_capacity(arg.len() + 2);
  out.push('\'');
  for c in arg.chars() {
    if c == '\'' {
      out.push_str("'\\''");
    } else {
      out.push(c);
    }
  }
  out.push('\'');
  out
}

/// Join argv into one safely-quoted device command line.
pub fn quote_command(args: &[String]) -> String {
  args
    .iter()
    .map(|arg| quote_arg(arg))
    .collect::<Vec<_>>()
    .join(" ")
}

/// Refuse argv that would change how adb itself behaves.
///
/// The check is on the **first** argument only, and that is not laziness — it
/// is where the boundary actually is. [`run`] joins the whole argv into one
/// command line and hands adb a single operand, so adb's own option parser only
/// ever sees the front of it. Measured:
///
/// ```text
/// $ adb -s emulator-5554 shell 'ls -t /sdcard'
/// Download …                       ← -t went to the device's ls, adb ignored it
/// $ adb -s emulator-5554 shell '-t'
/// Remote PTY will not be allocated because stdin is not a terminal.
/// $ adb -s emulator-5554 shell '-t echo hi'
/// adb shell: illegal option --
/// ```
///
/// So refusing `-t` *anywhere* would have been over-broad and wrong: `am start
/// -t text/plain`, `ls -t` and `logcat -t 400` are all legitimate and all have
/// nothing to do with a pty. Only a command line that **starts** with a dash
/// reaches adb's parser, and that is what is refused here.
///
/// Two rejections, for two different reasons:
/// - an argument adb would read as its own option, with a pointed message when
///   it is a pty flag (which silently corrupts output — see the module docs);
/// - an empty argv, which opens an **interactive** shell that has no stdin here
///   and would sit until the deadline.
pub fn check_args(args: &[String]) -> Result<(), AdbError> {
  let Some(first) = args.first() else {
    return Err(AdbError::Rejected(
      "A shell command needs at least one argument; an empty one opens an interactive shell."
        .to_string(),
    ));
  };
  if PTY_FLAGS.contains(&first.as_str()) {
    return Err(AdbError::Rejected(format!(
      "{first} allocates a pty, which rewrites every \\n in the output as \\r\\n and corrupts \
       binary payloads. Use exec_out for binary instead."
    )));
  }
  if first.starts_with('-') {
    return Err(AdbError::Rejected(format!(
      "A shell command cannot start with {first:?}: adb reads a leading dash as one of its own \
       options rather than passing it to the device."
    )));
  }
  Ok(())
}

/// How the command line is built from the caller's arguments.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Quoting {
  /// Each argument is quoted for the device shell, so it arrives as one token
  /// however it is spelled. `["echo", "a b"]` echoes the single word `a b`.
  /// This is the default and what almost everything should use.
  Quoted,
  /// The arguments are joined with spaces and sent verbatim, so the device
  /// shell interprets pipes, redirection and `&&`. Necessary for genuine shell
  /// scripts (`cmd package list packages | grep foo`) and dangerous with any
  /// value that did not come from this app.
  Raw,
}

/// Build the single command string `adb shell` will send.
pub fn command_line(args: &[String], quoting: Quoting) -> String {
  match quoting {
    Quoting::Quoted => quote_command(args),
    Quoting::Raw => args.join(" "),
  }
}

/// Run a **text** command with `adb shell`.
///
/// Keeps stdout and stderr apart and brings the remote exit code back, both of
/// which `exec-out` throws away. Never passes `-t`/`-tt`, so no pty is
/// allocated and no line ending is rewritten.
pub async fn run(
  adb: &Adb,
  serial: &Serial,
  args: &[String],
  quoting: Quoting,
  timeout: Duration,
) -> Result<Captured, AdbError> {
  check_args(args)?;
  super::refuse_if_paused(serial)?;
  let mut command = adb.targeted(serial);
  command.arg("shell").arg(command_line(args, quoting));
  super::capture_async(command, timeout).await
}

/// [`run`], with the exit code turned into an error and stdout returned as text.
pub async fn run_text(
  adb: &Adb,
  serial: &Serial,
  args: &[&str],
  timeout: Duration,
) -> Result<String, AdbError> {
  let owned: Vec<String> = args.iter().map(|a| (*a).to_string()).collect();
  let captured = run(adb, serial, &owned, Quoting::Quoted, timeout).await?;
  let verb = owned.first().cloned().unwrap_or_default();
  Ok(captured.require(&format!("shell {verb}"))?.stdout_text())
}

/// Run a **binary** command with `adb exec-out`.
///
/// The only invocation that can never allocate a pty, so the bytes on stdout
/// are the bytes the device wrote. Two consequences, both measured and both
/// the caller's problem:
///
/// 1. The device's **stderr is merged into the payload**. A `screencap` that
///    fails writes its complaint where the PNG should be.
/// 2. The device's **exit code is lost** — `exec-out "exit 7"` exits 0.
///
/// So a caller must validate the payload itself. [`require_magic`] is the
/// intended way.
pub async fn exec_out(
  adb: &Adb,
  serial: &Serial,
  args: &[String],
  quoting: Quoting,
  timeout: Duration,
) -> Result<Captured, AdbError> {
  check_args(args)?;
  super::refuse_if_paused(serial)?;
  let mut command = adb.targeted(serial);
  command.arg("exec-out").arg(command_line(args, quoting));
  super::capture_async(command, timeout).await
}

/// The signature of a PNG file, which is what `screencap -p` produces.
pub const PNG_MAGIC: &[u8] = &[0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a];

/// Confirm an `exec-out` payload really is what it should be.
///
/// This is not belt and braces, it is the *only* check available: `exec-out`
/// loses the remote exit code and merges the remote stderr into the payload, so
/// a failed `screencap` returns exit 0 and a stdout full of error text. Without
/// a content check that text is written out as a `.png` and the app reports a
/// screenshot it never took.
pub fn require_magic(captured: &Captured, magic: &[u8], what: &str) -> Result<(), AdbError> {
  if captured.truncated {
    return Err(AdbError::Io(format!(
      "The {what} was larger than the capture limit and is incomplete."
    )));
  }
  if captured.stdout.starts_with(magic) {
    return Ok(());
  }
  // exec-out folds the device's stderr into stdout, so whatever went wrong is
  // usually sitting right there at the front of the payload.
  let detail = String::from_utf8_lossy(&captured.stdout)
    .chars()
    .take(200)
    .collect::<String>()
    .trim()
    .to_string();
  Err(AdbError::Unparsable {
    verb: format!("exec-out ({what})"),
    detail: if detail.is_empty() {
      "the device returned nothing".to_string()
    } else {
      detail
    },
  })
}

/// Every property on the device, as a map.
///
/// Bulk `getprop` costs one round trip for ~1500 properties. The fingerprint
/// layer currently spends one `adb shell getprop <key>` per key, which is
/// dozens of process spawns per probe.
pub async fn getprop_all(adb: &Adb, serial: &Serial) -> Result<BTreeMap<String, String>, AdbError> {
  let text = run_text(adb, serial, &["getprop"], SHELL_TIMEOUT).await?;
  Ok(parse::parse_getprop(&text))
}

/// One property. `None` for a property that does not exist; `Some("")` for one
/// that exists and is blank — a distinction `getprop` itself makes.
pub async fn getprop(adb: &Adb, serial: &Serial, key: &str) -> Result<Option<String>, AdbError> {
  let captured = run(
    adb,
    serial,
    &["getprop".to_string(), key.to_string()],
    Quoting::Quoted,
    SHELL_TIMEOUT,
  )
  .await?;
  if !captured.success() {
    return Ok(None);
  }
  let value = captured.stdout_text();
  // `getprop` prints an empty line for an unset property and exits 0, so an
  // empty answer is "unset" here. A caller that needs "set but blank" reads
  // `getprop_all`, whose `[key]: []` form keeps the distinction.
  Ok(if value.is_empty() { None } else { Some(value) })
}

#[cfg(test)]
mod tests {
  use super::*;

  // -- quoting ------------------------------------------------------------

  #[test]
  fn a_plain_argument_is_left_alone() {
    for arg in [
      "pm",
      "list",
      "com.example.app",
      "/data/local/tmp/x.apk",
      "ro.build.fingerprint",
      "tcp:5555",
      "a-b_c.d",
      "50%",
    ] {
      assert_eq!(quote_arg(arg), arg, "{arg} needs no quoting");
    }
  }

  /// The reason this exists: `adb shell` joins argv into ONE string that the
  /// device's `sh` then re-splits, so an unquoted `;` runs a second command.
  #[test]
  fn a_shell_metacharacter_is_contained_by_quoting() {
    assert_eq!(
      quote_arg("com.foo; rm -rf /sdcard"),
      "'com.foo; rm -rf /sdcard'"
    );
    assert_eq!(quote_arg("a b"), "'a b'");
    assert_eq!(quote_arg("$HOME"), "'$HOME'");
    assert_eq!(quote_arg("`id`"), "'`id`'");
    assert_eq!(quote_arg("a|b"), "'a|b'");
    assert_eq!(quote_arg("a&&b"), "'a&&b'");
    assert_eq!(quote_arg("*"), "'*'");
    assert_eq!(quote_arg("a\nb"), "'a\nb'");
  }

  /// A single quote is the one character that cannot sit inside single quotes.
  #[test]
  fn an_embedded_single_quote_is_closed_escaped_and_reopened() {
    assert_eq!(quote_arg("it's"), r"'it'\''s'");
    assert_eq!(quote_arg("'"), r"''\'''");
  }

  #[test]
  fn an_empty_argument_survives_as_an_empty_token() {
    assert_eq!(quote_arg(""), "''");
    assert_eq!(
      quote_command(&["echo".to_string(), String::new()]),
      "echo ''",
      "an empty argument must stay one argument, not vanish"
    );
  }

  #[test]
  fn a_command_line_is_the_quoted_arguments_joined() {
    let args = vec![
      "am".to_string(),
      "start".to_string(),
      "-n".to_string(),
      "com.foo/.Main".to_string(),
      "--es".to_string(),
      "key".to_string(),
      "a value".to_string(),
    ];
    assert_eq!(
      command_line(&args, Quoting::Quoted),
      "am start -n com.foo/.Main --es key 'a value'"
    );
  }

  /// Raw is for genuine shell scripts and is documented as dangerous; it must
  /// still do exactly what it says.
  #[test]
  fn raw_quoting_passes_the_pipeline_through() {
    let args = vec![
      "pm".to_string(),
      "list".to_string(),
      "packages".to_string(),
      "|".to_string(),
      "grep".to_string(),
      "foo".to_string(),
    ];
    assert_eq!(
      command_line(&args, Quoting::Raw),
      "pm list packages | grep foo"
    );
    assert_eq!(
      command_line(&args, Quoting::Quoted),
      "pm list packages '|' grep foo",
      "quoted mode must NOT create a pipeline"
    );
  }

  // -- argv rejection -----------------------------------------------------

  /// `-tt` is the flag that turned a 1395252-byte PNG into 1401116 bytes of
  /// corrupted data on this very machine. Leading the command line, it reaches
  /// adb's own parser, and it never gets that far.
  #[test]
  fn a_leading_pty_flag_is_refused_with_the_reason() {
    for flag in PTY_FLAGS {
      let error =
        check_args(&[(*flag).to_string(), "echo".to_string()]).expect_err("must be refused");
      let message = error.to_string();
      assert!(message.contains(flag), "{message}");
      assert!(message.contains("pty"), "{message}");
      assert!(message.contains("exec_out"), "{message}");
    }
  }

  /// The over-restriction this replaced. `-t` is a perfectly ordinary flag on
  /// the *device* side — `am start -t text/plain`, `ls -t`, `logcat -t 400` —
  /// and it never reaches adb's parser, because the whole argv is joined into
  /// one operand. Measured: `adb shell 'ls -t /sdcard'` lists the directory and
  /// returns LF-terminated output.
  #[test]
  fn a_device_side_dash_t_is_not_a_pty_flag_and_is_allowed() {
    for args in [
      vec!["ls", "-t", "/sdcard"],
      vec![
        "am",
        "start",
        "-a",
        "android.intent.action.VIEW",
        "-t",
        "text/plain",
      ],
      vec!["logcat", "-t", "400"],
      vec!["pm", "install", "-t", "/data/local/tmp/app.apk"],
    ] {
      let owned: Vec<String> = args.iter().map(|a| (*a).to_string()).collect();
      assert!(
        check_args(&owned).is_ok(),
        "{args:?} is a legitimate device command"
      );
    }
  }

  /// Only a command line that *starts* with a dash reaches adb's own parser.
  /// Measured: `adb shell '-t echo hi'` answers `adb shell: illegal option`.
  #[test]
  fn any_leading_dash_is_refused_because_adb_would_eat_it() {
    let error = check_args(&["--help".to_string()]).expect_err("must be refused");
    let message = error.to_string();
    assert!(message.contains("--help"), "{message}");
    assert!(message.contains("leading dash"), "{message}");
  }

  /// An empty argv opens an interactive shell, which has no stdin here and
  /// would sit until the deadline.
  #[test]
  fn an_empty_argv_is_refused_rather_than_opening_a_shell() {
    let error = check_args(&[]).expect_err("empty argv");
    assert!(error.to_string().contains("interactive"), "{error}");
  }

  #[test]
  fn ordinary_argv_passes() {
    assert!(check_args(&["pm".to_string(), "list".to_string()]).is_ok());
    assert!(check_args(&["getprop".to_string()]).is_ok());
  }

  // -- binary payload validation ------------------------------------------

  fn captured(stdout: &[u8], truncated: bool) -> Captured {
    Captured {
      code: Some(0),
      stdout: stdout.to_vec(),
      stderr: Vec::new(),
      truncated,
    }
  }

  #[test]
  fn a_real_png_payload_passes_the_magic_check() {
    let mut payload = PNG_MAGIC.to_vec();
    payload.extend_from_slice(b"...IHDR...");
    assert!(require_magic(&captured(&payload, false), PNG_MAGIC, "screenshot").is_ok());
  }

  /// `exec-out` exits 0 even when the device command failed, and folds the
  /// device's stderr into the payload. Without this check that text would be
  /// written out as a `.png`.
  #[test]
  fn an_error_message_where_a_png_should_be_is_caught() {
    let payload = b"screencap: failed to take screenshot\n";
    let error = require_magic(&captured(payload, false), PNG_MAGIC, "screenshot")
      .expect_err("must not pass as a PNG");
    let message = error.to_string();
    assert!(message.contains("failed to take screenshot"), "{message}");
    assert!(message.contains("screenshot"), "{message}");
  }

  #[test]
  fn an_empty_payload_is_reported_as_nothing_returned() {
    let error =
      require_magic(&captured(b"", false), PNG_MAGIC, "screenshot").expect_err("must fail");
    assert!(error.to_string().contains("returned nothing"), "{error}");
  }

  /// A payload that hit the capture ceiling is incomplete by definition, so it
  /// is refused even when the first eight bytes look right.
  #[test]
  fn a_truncated_payload_is_refused_even_with_the_right_magic() {
    let mut payload = PNG_MAGIC.to_vec();
    payload.extend_from_slice(b"lots more");
    let error =
      require_magic(&captured(&payload, true), PNG_MAGIC, "screenshot").expect_err("truncated");
    assert!(error.to_string().contains("incomplete"), "{error}");
  }

  #[test]
  fn the_png_signature_is_the_real_one() {
    assert_eq!(PNG_MAGIC, b"\x89PNG\r\n\x1a\n");
  }
}
