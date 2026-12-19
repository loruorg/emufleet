//! Runs the installed Xray core for one share link. The core listens for
//! SOCKS5 on 127.0.0.1 with a random port and random credentials, so other
//! programs on this computer cannot use it, and the dialer connects through
//! that inbound.

use super::{xray_core, xray_link};
use crate::egress::dial::Socks5Dialer;
use crate::egress::upstream::{
  BoxStream, DialError, DialErrorKind, DialFuture, Dialer, SharedDialer, Target,
};
use crate::runtime::proc::{hidden_command, kill_and_reap};
use std::io::{Read, Seek, SeekFrom, Write};
use std::net::{Ipv4Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::process::{Child, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::net::TcpStream;

pub(super) const MISSING_CORE: &str = "Download the Xray core in Connect > Proxies first.";
/// The core starts in well under a second. The first run of a new file on
/// macOS waits for the system malware check, which is slow on a busy
/// computer.
const START_TIMEOUT: Duration = Duration::from_secs(15);
const START_POLL: Duration = Duration::from_millis(50);
/// A port picked free can be taken before the core binds it.
const PORT_ATTEMPTS: usize = 3;
const MAX_ERROR_CHARS: usize = 300;
const NAME: &str = "The Xray core";

pub async fn start(link: &str, data_root: &Path) -> Result<SharedDialer, DialError> {
  start_with(link, data_root, START_TIMEOUT).await
}

async fn start_with(
  link: &str,
  data_root: &Path,
  start_timeout: Duration,
) -> Result<SharedDialer, DialError> {
  let link = xray_link::parse(link)?;
  let (_, exe) = xray_core::installed(data_root)
    .ok_or_else(|| DialError::new(DialErrorKind::Unsupported, MISSING_CORE))?;
  let mut attempt = 0;
  loop {
    attempt += 1;
    match Core::spawn(&exe, &link, start_timeout).await {
      Ok(core) => {
        return Ok(Arc::new(XrayDialer {
          socks: core.socks(),
          core: Mutex::new(Some(core)),
        }));
      }
      Err(Start::PortTaken) if attempt < PORT_ATTEMPTS => continue,
      Err(Start::PortTaken) => {
        return Err(DialError::new(
          DialErrorKind::Unsupported,
          "The Xray core could not find a free local port.",
        ));
      }
      Err(Start::Failed(error)) => return Err(error),
    }
  }
}

enum Start {
  PortTaken,
  Failed(DialError),
}

/// A running core. Dropping it stops the process and removes its folder.
struct Core {
  child: Child,
  dir: PathBuf,
  proxy: SocketAddr,
  username: String,
  password: String,
}

impl Core {
  async fn spawn(
    exe: &Path,
    link: &xray_link::ShareLink,
    start_timeout: Duration,
  ) -> Result<Self, Start> {
    let failed = |e: std::io::Error| {
      Start::Failed(DialError::new(
        DialErrorKind::Unsupported,
        format!("The Xray core does not start: {e}."),
      ))
    };
    let port = std::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
      .and_then(|listener| listener.local_addr())
      .map_err(failed)?
      .port();
    let random = |bytes| xray_core::random_hex(bytes).ok_or_else(|| failed(no_randomness()));
    let (username, password) = (random(16)?, random(16)?);
    let dir = std::env::temp_dir().join(format!("emufleet-xray-{}", random(8)?));
    private_dir(&dir).map_err(failed)?;
    let log = dir.join("error.log");
    let config = xray_link::client_config(
      link,
      &xray_link::Inbound {
        port,
        username: &username,
        password: &password,
      },
      Some(&log),
    );
    let console = std::fs::File::create(dir.join("console.log"));
    let console_err = console.as_ref().ok().and_then(|f| f.try_clone().ok());
    let mut command = hidden_command(exe);
    // The config holds the link's secret. It goes in through stdin and never
    // touches the disk.
    command
      .args(["run", "-config", "stdin:", "-format", "json"])
      .current_dir(&dir)
      .stdin(Stdio::piped())
      .stdout(console.map_or_else(|_| Stdio::null(), Stdio::from))
      .stderr(console_err.map_or_else(Stdio::null, Stdio::from));
    let child = match command.spawn() {
      Ok(child) => child,
      Err(e) => {
        let _ = std::fs::remove_dir_all(&dir);
        return Err(failed(e));
      }
    };
    let mut core = Core {
      child,
      dir,
      proxy: (Ipv4Addr::LOCALHOST, port).into(),
      username,
      password,
    };
    if let Some(mut stdin) = core.child.stdin.take() {
      // A core that exits at once closes the pipe; the wait below reports it.
      let _ = stdin.write_all(config.to_string().as_bytes());
    }

    let deadline = Instant::now() + start_timeout;
    loop {
      if TcpStream::connect(core.proxy).await.is_ok() {
        return Ok(core);
      }
      if let Ok(Some(_)) = core.child.try_wait() {
        let output = core.output(link.secret());
        let taken = [
          "address already in use",
          "only one usage of each socket address",
        ]
        .iter()
        .any(|text| output.to_ascii_lowercase().contains(text));
        return Err(if taken {
          Start::PortTaken
        } else if output.is_empty() {
          Start::Failed(DialError::new(
            DialErrorKind::Unsupported,
            "The Xray core stopped at start.",
          ))
        } else {
          Start::Failed(DialError::new(
            DialErrorKind::Unsupported,
            format!("The Xray core stopped at start: {output}"),
          ))
        });
      }
      if Instant::now() >= deadline {
        return Err(Start::Failed(DialError::new(
          DialErrorKind::Timeout,
          format!(
            "The Xray core did not start in {} seconds.",
            start_timeout.as_secs()
          ),
        )));
      }
      tokio::time::sleep(START_POLL).await;
    }
  }

  /// The cause in the last error line the core wrote, without the link's
  /// secret or the inbound credentials.
  fn output(&self, secret: &str) -> String {
    let mut text = String::new();
    for name in ["console.log", "error.log"] {
      text.push_str(&tail(&self.dir.join(name)));
      text.push('\n');
    }
    for hidden in [secret, &self.username, &self.password] {
      if !hidden.is_empty() {
        text = text.replace(hidden, "…");
      }
    }
    let line = text
      .lines()
      .map(str::trim)
      .filter(|line| !line.is_empty())
      .rfind(|line| {
        let line = line.to_ascii_lowercase();
        line.contains("fail") || line.contains("error")
      })
      .or_else(|| text.lines().map(str::trim).rfind(|line| !line.is_empty()))
      .unwrap_or_default();
    // The core chains causes with " > "; the last one is the root. It starts
    // with the Go package that raised it, such as "infra/conf: ".
    let cause = line.rsplit(" > ").next().unwrap_or(line);
    let cause = match cause.split_once(": ") {
      Some((package, rest)) if package.contains('/') && !package.contains(' ') => rest,
      _ => cause,
    };
    let mut cause = cause.trim().to_string();
    if cause.chars().count() > MAX_ERROR_CHARS {
      cause = cause.chars().take(MAX_ERROR_CHARS).collect::<String>() + "…";
    } else if !cause.is_empty() && !cause.ends_with('.') {
      cause.push('.');
    }
    cause
  }

  fn running(&mut self) -> bool {
    matches!(self.child.try_wait(), Ok(None))
  }

  /// A dialer through this core's inbound, with its credentials.
  fn socks(&self) -> Socks5Dialer {
    Socks5Dialer::new(
      &self.proxy.ip().to_string(),
      self.proxy.port(),
      Some((self.username.clone(), self.password.clone())),
    )
    .named(NAME)
  }
}

fn no_randomness() -> std::io::Error {
  std::io::Error::other("the system gave no random bytes for the inbound credentials")
}

/// A folder only this user can read: the core's log names the sites the
/// device opens.
fn private_dir(dir: &Path) -> std::io::Result<()> {
  let mut builder = std::fs::DirBuilder::new();
  builder.recursive(true);
  #[cfg(unix)]
  std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
  builder.create(dir)
}

impl Drop for Core {
  fn drop(&mut self) {
    kill_and_reap(&mut self.child);
    let _ = std::fs::remove_dir_all(&self.dir);
  }
}

/// The last few kilobytes of a log file.
fn tail(path: &Path) -> String {
  const TAIL_BYTES: u64 = 8 * 1024;
  let Ok(mut file) = std::fs::File::open(path) else {
    return String::new();
  };
  let len = file.metadata().map(|m| m.len()).unwrap_or(0);
  let _ = file.seek(SeekFrom::Start(len.saturating_sub(TAIL_BYTES)));
  let mut bytes = Vec::new();
  let _ = file.read_to_end(&mut bytes);
  String::from_utf8_lossy(&bytes).into_owned()
}

struct XrayDialer {
  core: Mutex<Option<Core>>,
  socks: Socks5Dialer,
}

impl XrayDialer {
  async fn open(&self, target: &Target) -> Result<BoxStream, DialError> {
    let running = self
      .core
      .lock()
      .unwrap_or_else(|e| e.into_inner())
      .as_mut()
      .is_some_and(Core::running);
    if !running {
      return Err(DialError::new(
        DialErrorKind::Unreachable,
        "The Xray core is not running.",
      ));
    }
    self.socks.dial(target).await
  }
}

impl Dialer for XrayDialer {
  fn dial<'a>(&'a self, target: &'a Target) -> DialFuture<'a> {
    Box::pin(self.open(target))
  }

  fn close(&self) {
    drop(self.core.lock().unwrap_or_else(|e| e.into_inner()).take());
  }
}

#[cfg(test)]
#[path = "xray_tests.rs"]
mod tests;
