//! The emulator console line protocol, over TCP.
//!
//! # The protocol
//!
//! Each running emulator listens on `127.0.0.1:<console_port>` — the even port
//! the device already owns, allocated by [`crate::runtime::port_pool`]. On
//! connect it writes a banner and terminates it with `OK`:
//!
//! ```text
//! Android Console: type 'help' for a list of commands
//! OK
//! ```
//!
//! or, when it wants a token:
//!
//! ```text
//! Android Console: Authentication required
//! Android Console: type 'auth <auth_token>' to authenticate
//! Android Console: you can find your <auth_token> in '<path>'
//! OK
//! ```
//!
//! After that it is request/response: one command line in, zero or more data
//! lines out, terminated by a line that begins `OK` or `KO`.
//!
//! # Why the banner decides the auth policy
//!
//! The second banner is the emulator stating its own policy, and it cannot go
//! stale. Deciding from the token file instead would mean guessing — see
//! [`crate::console::auth`] for the specific guess that is not verified here.
//!
//! # Framing
//!
//! `KO` is **not** always followed by a colon. The shipped binary contains both
//! `KO: Usage: "capacity <percentage>"` and `KO usage: "phonenumber
//! <gsm-formatted number>"`. A terminator check that insisted on `KO:` would
//! hang on the second one until the read deadline, so [`classify_line`] accepts
//! `KO`/`OK` followed by end-of-line, a colon, or whitespace.

use super::{ConsoleError, ConsoleErrorKind};
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpStream;
use tokio::net::tcp::{OwnedReadHalf, OwnedWriteHalf};

/// The line the emulator prints when it wants a token before anything else.
const AUTH_REQUIRED_MARKER: &str = "authentication required";

/// A reply longer than this is a broken peer, not an answer. `avd snapshot
/// list` and `event codes` are the longest real replies and are far under it.
const MAX_REPLY_LINES: usize = 4096;

/// Likewise for bytes, so a peer that never sends a terminator cannot grow the
/// buffer without bound before the deadline fires.
const MAX_REPLY_BYTES: usize = 1 << 20;

/// What a single line of a reply means to the framing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LineKind {
  /// Payload. Collect it and keep reading.
  Data,
  /// Terminator, success.
  Ok,
  /// Terminator, failure.
  Ko,
}

/// Classify one reply line. Pure, and the whole of the framing rule.
///
/// A marker counts only when the line is exactly `OK`/`KO` or continues with a
/// colon or whitespace, so a data line such as `OKAY` or a snapshot named
/// `KOALA` is payload rather than a terminator.
pub fn classify_line(line: &str) -> LineKind {
  let line = line.trim_end_matches(['\r', '\n']);
  for (prefix, kind) in [("OK", LineKind::Ok), ("KO", LineKind::Ko)] {
    if let Some(rest) = line.strip_prefix(prefix)
      && rest
        .chars()
        .next()
        .is_none_or(|c| c == ':' || c.is_whitespace())
    {
      return kind;
    }
  }
  LineKind::Data
}

/// The text a terminator carried, with its marker and punctuation removed.
///
/// `OK: sending $GPGGA` yields `sending $GPGGA`; a bare `OK` yields an empty
/// string.
pub fn terminator_text(line: &str) -> String {
  let line = line.trim_end_matches(['\r', '\n']);
  let rest = line
    .strip_prefix("OK")
    .or_else(|| line.strip_prefix("KO"))
    .unwrap_or(line);
  rest.trim_start_matches(':').trim().to_string()
}

/// Whether a banner said a token is required. Pure, so the two banner shapes
/// are testable without a socket.
pub fn banner_requires_auth(lines: &[String]) -> bool {
  lines
    .iter()
    .any(|line| line.to_ascii_lowercase().contains(AUTH_REQUIRED_MARKER))
}

/// Fold a finished reply into the shape callers want.
///
/// The terminator's own text is appended as a final line when it carries any,
/// because it is often the entire answer: `geo fix` replies `OK: sending ...`
/// and nothing else. Dropping it would hand the caller an empty success.
fn finish(mut data: Vec<String>, terminator: &str, kind: LineKind) -> Result<Vec<String>, String> {
  let text = terminator_text(terminator);
  match kind {
    LineKind::Ko => Err(if text.is_empty() {
      "the emulator refused the command".to_string()
    } else {
      text
    }),
    _ => {
      if !text.is_empty() {
        data.push(text);
      }
      Ok(data)
    }
  }
}

/// One live console connection. Not `Clone`: a console is a single serialized
/// request/response channel, and two callers interleaving on it would read each
/// other's replies. [`crate::console::pool`] is what enforces that.
#[derive(Debug)]
pub struct ConsoleConnection {
  reader: BufReader<OwnedReadHalf>,
  writer: OwnedWriteHalf,
  port: u16,
  requires_auth: bool,
  authenticated: bool,
}

impl ConsoleConnection {
  /// Connect to a console port and read its banner.
  ///
  /// Succeeds even when the banner demands a token; [`Self::requires_auth`]
  /// then reports so and [`Self::authenticate`] is the next call.
  pub async fn connect(
    port: u16,
    connect_timeout: Duration,
    read_timeout: Duration,
  ) -> Result<Self, ConsoleError> {
    let stream =
      match tokio::time::timeout(connect_timeout, TcpStream::connect(("127.0.0.1", port))).await {
        Ok(Ok(stream)) => stream,
        Ok(Err(error)) => {
          return Err(ConsoleError::new(
            ConsoleErrorKind::Unreachable,
            format!("could not reach the emulator console on port {port}: {error}"),
          ));
        }
        Err(_) => {
          return Err(ConsoleError::new(
            ConsoleErrorKind::Timeout,
            format!("the emulator console on port {port} did not accept a connection in time"),
          ));
        }
      };
    // Replies are short and latency matters more than packet count here: a
    // console round trip sits between a user's click and the device reacting.
    let _ = stream.set_nodelay(true);

    let (read_half, writer) = stream.into_split();
    let mut connection = Self {
      reader: BufReader::new(read_half),
      writer,
      port,
      requires_auth: false,
      authenticated: false,
    };

    let banner = connection.read_reply(read_timeout).await?;
    let banner = banner.map_err(|message| {
      ConsoleError::new(
        ConsoleErrorKind::Unreachable,
        format!("the emulator console on port {port} refused the connection: {message}"),
      )
    })?;
    connection.requires_auth = banner_requires_auth(&banner);
    Ok(connection)
  }

  /// True when the connection may carry verbs: either no token was demanded,
  /// or one was accepted.
  ///
  /// [`crate::console::pool`] checks this before reusing a pooled socket. That
  /// is not belt-and-braces over `open`, which authenticates before returning:
  /// it makes the invariant *enforced* rather than assumed, so a future path
  /// that pools a connection before authenticating gets a fresh one instead of
  /// a refusal the user cannot act on.
  pub fn is_usable(&self) -> bool {
    !self.requires_auth || self.authenticated
  }

  /// Whether the banner demanded `auth <token>`.
  pub fn requires_auth(&self) -> bool {
    self.requires_auth
  }

  /// Answer the auth challenge.
  ///
  /// The token is never logged, and the emulator's own refusal text is passed
  /// through so a mismatch says which of the three documented reasons it was.
  pub async fn authenticate(&mut self, token: &str, timeout: Duration) -> Result<(), ConsoleError> {
    match self.command(&format!("auth {token}"), timeout).await {
      Ok(_) => {
        self.authenticated = true;
        Ok(())
      }
      Err(error) if error.kind == ConsoleErrorKind::Refused => Err(ConsoleError::new(
        ConsoleErrorKind::Auth,
        format!("the emulator console rejected the token: {}", error.message),
      )),
      Err(error) => Err(error),
    }
  }

  /// Send a rendered verb and read its reply.
  ///
  /// The `Ok` payload is the reply's data lines, plus the terminator's own text
  /// when it carried any. An emulator `KO` becomes
  /// [`ConsoleErrorKind::Refused`] carrying that text — a complete, correctly
  /// framed answer, so the connection stays usable. Every other error means the
  /// stream is no longer in a known state and the caller must drop it.
  pub async fn command(
    &mut self,
    line: &str,
    timeout: Duration,
  ) -> Result<Vec<String>, ConsoleError> {
    debug_assert!(
      !line.contains('\n') && !line.contains('\r'),
      "a rendered verb must be a single line"
    );
    let payload = format!("{line}\r\n");
    if let Err(error) = self.writer.write_all(payload.as_bytes()).await {
      return Err(self.closed(error));
    }
    if let Err(error) = self.writer.flush().await {
      return Err(self.closed(error));
    }
    self
      .read_reply(timeout)
      .await?
      .map_err(|message| ConsoleError::new(ConsoleErrorKind::Refused, message))
  }

  fn closed(&self, error: std::io::Error) -> ConsoleError {
    ConsoleError::new(
      ConsoleErrorKind::Closed,
      format!(
        "the emulator console on port {} closed the connection: {error}",
        self.port
      ),
    )
  }

  /// Read lines until a terminator, under one deadline for the whole reply.
  ///
  /// The outer `Result` is a transport failure; the inner one is the
  /// emulator's own `OK`/`KO` verdict. Keeping them apart is what lets a `KO`
  /// leave the connection alive while a timeout does not.
  async fn read_reply(
    &mut self,
    timeout: Duration,
  ) -> Result<Result<Vec<String>, String>, ConsoleError> {
    match tokio::time::timeout(timeout, self.read_until_terminator()).await {
      Ok(result) => result,
      Err(_) => Err(ConsoleError::new(
        ConsoleErrorKind::Timeout,
        format!(
          "the emulator console on port {} did not answer within {timeout:?}",
          self.port
        ),
      )),
    }
  }

  async fn read_until_terminator(&mut self) -> Result<Result<Vec<String>, String>, ConsoleError> {
    let mut data = Vec::new();
    let mut bytes = 0usize;
    loop {
      let mut line = String::new();
      match self.reader.read_line(&mut line).await {
        // A clean EOF mid-command: the emulator went away, which is what
        // happens when the user stops the device while a call is in flight.
        Ok(0) => {
          return Err(ConsoleError::new(
            ConsoleErrorKind::Closed,
            format!(
              "the emulator console on port {} hung up before answering",
              self.port
            ),
          ));
        }
        Ok(read) => bytes += read,
        Err(error) => return Err(self.closed(error)),
      }

      match classify_line(&line) {
        LineKind::Data => {
          if data.len() >= MAX_REPLY_LINES || bytes > MAX_REPLY_BYTES {
            return Err(ConsoleError::new(
              ConsoleErrorKind::Closed,
              format!(
                "the emulator console on port {} sent an unterminated reply",
                self.port
              ),
            ));
          }
          data.push(line.trim_end_matches(['\r', '\n']).to_string());
        }
        kind => return Ok(finish(data, &line, kind)),
      }
    }
  }
}

/// Parse the text `adb -s emulator-<port> emu <verb>` printed.
///
/// The same framing rules, applied to a captured stdout rather than a socket.
/// `adb` exits zero whatever the console said, so the verdict has to come from
/// the text. When no terminator is present at all — an `adb` that swallowed it
/// — every line is treated as data, because a missing terminator on a
/// successful exit is not evidence of refusal.
/// Whether `text` carries an `OK`/`KO` terminator at all. Pure.
///
/// The terminator is the only proof that `adb emu` reached the console, because
/// `adb` exits zero whatever the console answered and [`parse_adb_output`]
/// therefore has to treat an unterminated reply as data. Paired with a non-zero
/// exit status this separates "the console said nothing" from "adb never got
/// there" — an `adb` that cannot connect prints its reason on stderr, leaves
/// stdout empty, and that empty stdout parses to an empty *successful* reply.
pub fn saw_terminator(text: &str) -> bool {
  text
    .lines()
    .any(|line| !matches!(classify_line(line), LineKind::Data))
}

pub fn parse_adb_output(text: &str) -> Result<Vec<String>, String> {
  let mut data = Vec::new();
  for line in text.lines() {
    match classify_line(line) {
      LineKind::Data => {
        let line = line.trim_end_matches('\r');
        // `adb emu` pads its output with blank lines on some platforms.
        if !line.trim().is_empty() {
          data.push(line.to_string());
        }
      }
      kind => return finish(data, line, kind),
    }
  }
  Ok(data)
}

#[cfg(test)]
pub(crate) mod fake {
  //! An in-process console that speaks the real protocol.
  //!
  //! This is deliberately a *server*, not a mock: it accepts a TCP connection,
  //! writes a real banner, demands a real `auth` line and frames real replies,
  //! so the client is exercised end to end over a socket. Nothing about the
  //! client is stubbed out.

  use std::sync::{Arc, Mutex};
  use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
  use tokio::net::TcpListener;

  /// Builds the reply for one command line, terminator included.
  pub type Responder = Arc<dyn Fn(&str) -> Vec<String> + Send + Sync>;

  /// How the fake should behave for one test.
  #[derive(Clone)]
  pub struct FakeConfig {
    /// Print the auth banner and refuse verbs until `auth <token>` arrives.
    pub require_auth: bool,
    /// The token `auth` must carry.
    pub token: String,
    /// Reply for a command line. Return the full reply including its
    /// terminator line.
    pub responder: Responder,
    /// Hang up without answering the first verb, to exercise a mid-command
    /// close.
    pub hang_up_on_command: bool,
    /// Accept the connection but never write the banner.
    pub silent_banner: bool,
    /// Wait this long before answering a verb, to exercise the deadline.
    pub stall: Option<std::time::Duration>,
  }

  impl Default for FakeConfig {
    fn default() -> Self {
      Self {
        require_auth: false,
        token: "correct-token".to_string(),
        responder: Arc::new(|_| vec!["OK".to_string()]),
        hang_up_on_command: false,
        silent_banner: false,
        stall: None,
      }
    }
  }

  /// A running fake console.
  pub struct FakeConsole {
    pub port: u16,
    received: Arc<Mutex<Vec<String>>>,
    handle: tokio::task::JoinHandle<()>,
  }

  impl Drop for FakeConsole {
    fn drop(&mut self) {
      self.handle.abort();
    }
  }

  impl FakeConsole {
    /// Bind an ephemeral loopback port and serve until dropped.
    pub async fn start(config: FakeConfig) -> Self {
      let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
      let port = listener.local_addr().expect("addr").port();
      let received = Arc::new(Mutex::new(Vec::new()));
      let log = Arc::clone(&received);

      let handle = tokio::spawn(async move {
        loop {
          let Ok((stream, _)) = listener.accept().await else {
            return;
          };
          let config = config.clone();
          let log = Arc::clone(&log);
          tokio::spawn(async move { serve(stream, config, log).await });
        }
      });

      Self {
        port,
        received,
        handle,
      }
    }

    /// Every command line the fake was sent, in order, exactly as it arrived
    /// on the wire. This is what pins the rendered bytes.
    pub fn received(&self) -> Vec<String> {
      self
        .received
        .lock()
        .map(|lines| lines.clone())
        .unwrap_or_default()
    }
  }

  async fn serve(stream: tokio::net::TcpStream, config: FakeConfig, log: Arc<Mutex<Vec<String>>>) {
    let (read_half, mut writer) = stream.into_split();
    let mut reader = BufReader::new(read_half);

    if config.silent_banner {
      // Hold the connection open saying nothing, so the client's banner read
      // has to hit its own deadline.
      tokio::time::sleep(std::time::Duration::from_secs(30)).await;
      return;
    }

    let banner = if config.require_auth {
      concat!(
        "Android Console: Authentication required\r\n",
        "Android Console: type 'auth <auth_token>' to authenticate\r\n",
        "Android Console: you can find your <auth_token> in ",
        "'/home/user/.emulator_console_auth_token'\r\n",
        "OK\r\n"
      )
    } else {
      "Android Console: type 'help' for a list of commands\r\nOK\r\n"
    };
    if writer.write_all(banner.as_bytes()).await.is_err() {
      return;
    }

    let mut authenticated = !config.require_auth;
    loop {
      let mut line = String::new();
      match reader.read_line(&mut line).await {
        Ok(0) | Err(_) => return,
        Ok(_) => {}
      }
      let line = line.trim_end_matches(['\r', '\n']).to_string();

      if let Some(token) = line.strip_prefix("auth ") {
        let reply = if token == config.token {
          "Android Console: type 'help' for a list of commands\r\nOK\r\n".to_string()
        } else {
          authenticated = false;
          "KO: authentication token does not match ~/.emulator_console_auth_token\r\n".to_string()
        };
        if token == config.token {
          authenticated = true;
        }
        if writer.write_all(reply.as_bytes()).await.is_err() {
          return;
        }
        continue;
      }

      if let Ok(mut lines) = log.lock() {
        lines.push(line.clone());
      }

      if config.hang_up_on_command {
        return;
      }
      if !authenticated {
        let _ = writer
          .write_all(b"KO: missing authentication token\r\n")
          .await;
        continue;
      }
      if let Some(stall) = config.stall {
        tokio::time::sleep(stall).await;
      }

      let mut reply = String::new();
      for part in (config.responder)(&line) {
        reply.push_str(&part);
        reply.push_str("\r\n");
      }
      if writer.write_all(reply.as_bytes()).await.is_err() {
        return;
      }
    }
  }
}

#[cfg(test)]
mod tests {
  use super::fake::{FakeConfig, FakeConsole};
  use super::{
    ConsoleConnection, ConsoleErrorKind, LineKind, banner_requires_auth, classify_line,
    parse_adb_output, saw_terminator, terminator_text,
  };
  use std::sync::Arc;
  use std::time::Duration;

  const QUICK: Duration = Duration::from_secs(5);

  // -- framing ---------------------------------------------------------------

  #[test]
  fn a_bare_ok_terminates() {
    assert_eq!(classify_line("OK"), LineKind::Ok);
    assert_eq!(classify_line("OK\r\n"), LineKind::Ok);
  }

  #[test]
  fn an_ok_with_a_payload_terminates() {
    assert_eq!(classify_line("OK: sending $GPGGA"), LineKind::Ok);
    assert_eq!(terminator_text("OK: sending $GPGGA"), "sending $GPGGA");
  }

  #[test]
  fn a_ko_terminates_with_or_without_its_colon() {
    // Both forms are in the shipped binary. Insisting on the colon would hang
    // on `phonenumber` and `resize-display` until the deadline.
    assert_eq!(classify_line("KO: bad argument"), LineKind::Ko);
    assert_eq!(
      classify_line(r#"KO usage: "phonenumber <gsm-formatted number>""#),
      LineKind::Ko
    );
    assert_eq!(classify_line("KO"), LineKind::Ko);
  }

  #[test]
  fn a_data_line_that_merely_starts_with_the_letters_is_not_a_terminator() {
    assert_eq!(classify_line("OKAY"), LineKind::Data);
    assert_eq!(classify_line("KOALA"), LineKind::Data);
    assert_eq!(classify_line("OKratio=3"), LineKind::Data);
  }

  #[test]
  fn terminator_text_strips_the_marker_and_its_punctuation() {
    assert_eq!(terminator_text("OK"), "");
    assert_eq!(terminator_text("KO: missing argument"), "missing argument");
    assert_eq!(terminator_text("KO usage: \"fold\""), "usage: \"fold\"");
  }

  #[test]
  fn the_auth_banner_is_recognised_and_the_plain_one_is_not() {
    let plain = vec!["Android Console: type 'help' for a list of commands".to_string()];
    assert!(!banner_requires_auth(&plain));

    let guarded = vec![
      "Android Console: Authentication required".to_string(),
      "Android Console: type 'auth <auth_token>' to authenticate".to_string(),
    ];
    assert!(banner_requires_auth(&guarded));
  }

  // -- against the fake server ----------------------------------------------

  #[tokio::test]
  async fn an_unauthenticated_console_answers_a_verb() {
    let fake = FakeConsole::start(FakeConfig {
      responder: Arc::new(|_| vec!["Pixel_8".to_string(), "OK".to_string()]),
      ..FakeConfig::default()
    })
    .await;

    let mut connection = ConsoleConnection::connect(fake.port, QUICK, QUICK)
      .await
      .expect("connect");
    assert!(!connection.requires_auth());
    assert!(connection.is_usable());

    let reply = connection.command("avd name", QUICK).await.expect("reply");
    assert_eq!(reply, vec!["Pixel_8".to_string()]);
    assert_eq!(fake.received(), vec!["avd name".to_string()]);
  }

  #[tokio::test]
  async fn an_authenticated_console_refuses_until_the_token_arrives() {
    let fake = FakeConsole::start(FakeConfig {
      require_auth: true,
      responder: Arc::new(|_| vec!["OK".to_string()]),
      ..FakeConfig::default()
    })
    .await;

    let mut connection = ConsoleConnection::connect(fake.port, QUICK, QUICK)
      .await
      .expect("connect");
    assert!(connection.requires_auth());
    assert!(!connection.is_usable(), "no token has been sent yet");

    let refused = connection
      .command("ping", QUICK)
      .await
      .expect_err("refused");
    assert_eq!(refused.kind, ConsoleErrorKind::Refused);
    assert!(refused.message.contains("missing authentication token"));

    connection
      .authenticate("correct-token", QUICK)
      .await
      .expect("auth");
    assert!(connection.is_usable());
    connection.command("ping", QUICK).await.expect("ping");
  }

  #[tokio::test]
  async fn a_wrong_token_is_an_auth_error_not_a_refusal() {
    let fake = FakeConsole::start(FakeConfig {
      require_auth: true,
      ..FakeConfig::default()
    })
    .await;

    let mut connection = ConsoleConnection::connect(fake.port, QUICK, QUICK)
      .await
      .expect("connect");
    let error = connection
      .authenticate("wrong", QUICK)
      .await
      .expect_err("should be rejected");
    assert_eq!(error.kind, ConsoleErrorKind::Auth);
    assert!(
      error.message.contains("does not match"),
      "the emulator's own reason should survive: {}",
      error.message
    );
    assert!(!connection.is_usable());
  }

  #[tokio::test]
  async fn a_ko_reply_becomes_a_refusal_carrying_the_emulators_text() {
    let fake = FakeConsole::start(FakeConfig {
      responder: Arc::new(|_| {
        vec!["KO: invalid longitude value. Should be in [-180,+180] range".to_string()]
      }),
      ..FakeConfig::default()
    })
    .await;

    let mut connection = ConsoleConnection::connect(fake.port, QUICK, QUICK)
      .await
      .expect("connect");
    let error = connection
      .command("geo fix 999 0", QUICK)
      .await
      .expect_err("KO");
    assert_eq!(error.kind, ConsoleErrorKind::Refused);
    assert_eq!(
      error.message,
      "invalid longitude value. Should be in [-180,+180] range"
    );
  }

  #[tokio::test]
  async fn a_refusal_leaves_the_connection_usable() {
    // A KO is a complete, correctly framed answer, so the stream is still in a
    // known state and the next command must work on the same socket.
    let fake = FakeConsole::start(FakeConfig {
      responder: Arc::new(|line| {
        if line.starts_with("geo") {
          vec!["KO: bad argument".to_string()]
        } else {
          vec!["Pixel_8".to_string(), "OK".to_string()]
        }
      }),
      ..FakeConfig::default()
    })
    .await;

    let mut connection = ConsoleConnection::connect(fake.port, QUICK, QUICK)
      .await
      .expect("connect");
    assert!(connection.command("geo fix x", QUICK).await.is_err());
    let reply = connection.command("avd name", QUICK).await.expect("reply");
    assert_eq!(reply, vec!["Pixel_8".to_string()]);
  }

  #[tokio::test]
  async fn several_data_lines_are_collected_in_order() {
    let fake = FakeConsole::start(FakeConfig {
      responder: Arc::new(|_| {
        vec![
          "default_boot".to_string(),
          "clean".to_string(),
          "before-login".to_string(),
          "OK".to_string(),
        ]
      }),
      ..FakeConfig::default()
    })
    .await;

    let mut connection = ConsoleConnection::connect(fake.port, QUICK, QUICK)
      .await
      .expect("connect");
    let reply = connection
      .command("avd snapshot list", QUICK)
      .await
      .expect("reply");
    assert_eq!(reply, vec!["default_boot", "clean", "before-login"]);
  }

  #[tokio::test]
  async fn a_terminator_payload_survives_as_the_last_line() {
    // `geo fix` answers `OK: sending ...` and nothing else; dropping the
    // terminator's text would hand the caller an empty success.
    let fake = FakeConsole::start(FakeConfig {
      responder: Arc::new(|_| vec!["OK: sending $GPGGA".to_string()]),
      ..FakeConfig::default()
    })
    .await;

    let mut connection = ConsoleConnection::connect(fake.port, QUICK, QUICK)
      .await
      .expect("connect");
    let reply = connection
      .command("geo fix 1 2", QUICK)
      .await
      .expect("reply");
    assert_eq!(reply, vec!["sending $GPGGA".to_string()]);
  }

  #[tokio::test]
  async fn a_console_that_hangs_up_mid_command_is_a_closed_error() {
    let fake = FakeConsole::start(FakeConfig {
      hang_up_on_command: true,
      ..FakeConfig::default()
    })
    .await;

    let mut connection = ConsoleConnection::connect(fake.port, QUICK, QUICK)
      .await
      .expect("connect");
    let error = connection.command("ping", QUICK).await.expect_err("EOF");
    assert_eq!(error.kind, ConsoleErrorKind::Closed);
  }

  #[tokio::test]
  async fn a_console_that_never_answers_hits_the_command_deadline() {
    let fake = FakeConsole::start(FakeConfig {
      stall: Some(Duration::from_secs(30)),
      ..FakeConfig::default()
    })
    .await;

    let mut connection = ConsoleConnection::connect(fake.port, QUICK, QUICK)
      .await
      .expect("connect");
    let started = std::time::Instant::now();
    let error = connection
      .command("ping", Duration::from_millis(150))
      .await
      .expect_err("should time out");
    assert_eq!(error.kind, ConsoleErrorKind::Timeout);
    assert!(
      started.elapsed() < Duration::from_secs(5),
      "returned after {:?}",
      started.elapsed()
    );
  }

  #[tokio::test]
  async fn a_console_that_never_sends_a_banner_hits_the_connect_deadline() {
    let fake = FakeConsole::start(FakeConfig {
      silent_banner: true,
      ..FakeConfig::default()
    })
    .await;

    let error = ConsoleConnection::connect(fake.port, QUICK, Duration::from_millis(150))
      .await
      .expect_err("should time out");
    assert_eq!(error.kind, ConsoleErrorKind::Timeout);
  }

  #[tokio::test]
  async fn nothing_listening_is_unreachable_rather_than_a_hang() {
    // Bind and drop, so the port is almost certainly free and closed.
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
      .await
      .expect("bind");
    let port = listener.local_addr().expect("addr").port();
    drop(listener);

    let error = ConsoleConnection::connect(port, QUICK, QUICK)
      .await
      .expect_err("nothing there");
    assert!(matches!(
      error.kind,
      ConsoleErrorKind::Unreachable | ConsoleErrorKind::Timeout
    ));
  }

  #[tokio::test]
  async fn the_exact_rendered_bytes_reach_the_wire() {
    use crate::console::verb::Verb;

    let fake = FakeConsole::start(FakeConfig::default()).await;
    let mut connection = ConsoleConnection::connect(fake.port, QUICK, QUICK)
      .await
      .expect("connect");

    let verb = Verb::GeoFix {
      longitude: -0.1276,
      latitude: 51.5072,
      altitude: None,
      satellites: None,
      velocity: None,
    };
    connection
      .command(&verb.render(), QUICK)
      .await
      .expect("reply");
    assert_eq!(
      fake.received(),
      vec!["geo fix -0.1276 51.5072".to_string()],
      "longitude must arrive first"
    );
  }

  // -- the adb fallback's parser --------------------------------------------

  #[test]
  fn adb_output_is_framed_by_the_same_rules() {
    assert_eq!(
      parse_adb_output("Pixel_8\nOK\n"),
      Ok(vec!["Pixel_8".to_string()])
    );
    assert_eq!(
      parse_adb_output("KO: bad argument\n"),
      Err("bad argument".to_string())
    );
    assert_eq!(
      parse_adb_output("OK: sending $GPGGA\n"),
      Ok(vec!["sending $GPGGA".to_string()])
    );
  }

  #[test]
  fn adb_output_with_no_terminator_is_still_data() {
    // Not evidence of refusal: some `adb` builds swallow the trailing OK.
    assert_eq!(
      parse_adb_output("Pixel_8\n"),
      Ok(vec!["Pixel_8".to_string()])
    );
    assert_eq!(parse_adb_output(""), Ok(vec![]));
  }

  #[test]
  fn adb_output_drops_blank_padding_lines() {
    assert_eq!(
      parse_adb_output("\r\nPixel_8\r\n\r\nOK\r\n"),
      Ok(vec!["Pixel_8".to_string()])
    );
  }

  /// The terminator is the only proof `adb emu` reached the console, because
  /// the two failures it cannot otherwise tell apart — an empty successful
  /// reply and an `adb` that never connected — both arrive as empty stdout.
  /// Paired with the exit status in `pool::send_over_adb`, this is what makes
  /// the second one an error instead of a success.
  #[test]
  fn a_terminator_is_seen_only_when_one_is_there() {
    assert!(saw_terminator("Pixel_9a\nOK"));
    assert!(saw_terminator("OK: sending $GPGGA"));
    assert!(saw_terminator("KO: unknown command, try 'help'"));
    assert!(saw_terminator("\r\nPixel_8\r\n\r\nOK\r\n"));

    // What a failed `adb` leaves behind: nothing on stdout at all.
    assert!(!saw_terminator(""));
    assert!(!saw_terminator("Pixel_8\n"));
    // And the framing rule still holds here: `OKAY` and a snapshot named
    // `KOALA` are payload, not terminators.
    assert!(!saw_terminator("OKAY\nKOALA"));
  }
}
