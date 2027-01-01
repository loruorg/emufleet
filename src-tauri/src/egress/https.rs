//! One small HTTPS request through a route, for what a public service knows
//! about its exit.

use super::upstream::{Dialer, Target};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

const MAX_BYTES: usize = 64 * 1024;

/// The answer with its head, as text. It says nothing about this computer or
/// its user. A failure is a sentence.
pub async fn get(dialer: &dyn Dialer, host: &str, path: &str) -> Result<String, String> {
  let target = Target::Domain(host.to_string(), 443);
  let stream = dialer.dial(&target).await.map_err(|e| e.message)?;
  let tls = super::dial::tls_connector().map_err(|e| e.message)?;
  let mut stream = tls
    .connect(host, stream)
    .await
    .map_err(|e| format!("The TLS handshake with {host} through the route failed: {e}."))?;
  let request = format!(
    "GET {path} HTTP/1.1\r\nHost: {host}\r\nUser-Agent: EmuFleet\r\nAccept: */*\r\nConnection: close\r\n\r\n"
  );
  let failed = |e: std::io::Error| format!("The request to {host} through the route failed: {e}.");
  stream.write_all(request.as_bytes()).await.map_err(failed)?;
  let mut answer = Vec::new();
  let mut chunk = [0u8; 4096];
  loop {
    let read = stream.read(&mut chunk).await.map_err(failed)?;
    if read == 0 || answer.len() > MAX_BYTES {
      break;
    }
    answer.extend_from_slice(&chunk[..read]);
  }
  let text = String::from_utf8_lossy(&answer).into_owned();
  let status = text
    .lines()
    .next()
    .and_then(|line| line.split_whitespace().nth(1))
    .and_then(|code| code.parse::<u16>().ok());
  if status != Some(200) {
    return Err(format!(
      "{host} answered through the route with HTTP {}.",
      status.map_or_else(|| "nothing".to_string(), |s| s.to_string())
    ));
  }
  Ok(text)
}
