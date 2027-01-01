//! One large file. A download that was cut off goes on where it stopped.

use super::cancel::CancellationToken;
use super::http::{FetchError, MAX_ATTEMPTS, SEND_DEADLINE, http_client, retry_delay};
use futures_util::StreamExt;
use reqwest::header::{CONTENT_RANGE, RANGE};
use std::path::Path;
use std::time::Duration;
use tokio::io::AsyncWriteExt;
use tokio::time::timeout;

/// The longest time without a byte.
const STALL_TIMEOUT: Duration = Duration::from_secs(60);

/// Why there is no file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Stopped {
  /// A person stopped it. What arrived stays for the next time.
  Cancelled,
  Failed(String),
}

/// `bytes 3-5/6` has 6 in all.
fn total_of_range(value: &str) -> Option<u64> {
  value.split('/').nth(1)?.trim().parse().ok()
}

fn length(path: &Path) -> u64 {
  std::fs::metadata(path).map_or(0, |meta| meta.len())
}

/// Why one try has ended.
enum Cut {
  Cancelled,
  Error(FetchError),
}

impl From<FetchError> for Cut {
  fn from(error: FetchError) -> Self {
    Self::Error(error)
  }
}

struct Transfer<'a> {
  url: &'a str,
  size: u64,
  path: &'a Path,
  cancel: &'a CancellationToken,
}

impl Transfer<'_> {
  async fn send(&self, request: reqwest::RequestBuilder) -> Result<reqwest::Response, Cut> {
    let answer = tokio::select! {
      biased;
      () = self.cancel.cancelled() => return Err(Cut::Cancelled),
      answer = timeout(SEND_DEADLINE, request.send()) => answer,
    };
    let response = answer
      .map_err(|_| FetchError::Transient(format!("no response within {SEND_DEADLINE:?}")))?
      .map_err(|e| FetchError::Transient(format!("download {}: {e}", self.url)))?;
    Ok(response)
  }

  async fn attempt(&self, progress: &impl Fn(u64, u64)) -> Result<(), Cut> {
    let Self { url, path, .. } = *self;
    let client = http_client().map_err(FetchError::Permanent)?;
    let mut there = length(path);
    let mut request = client.get(url);
    if there > 0 {
      request = request.header(RANGE, format!("bytes={there}-"));
    }
    let mut response = self.send(request).await?;
    if response.status().as_u16() == 416 && there > 0 {
      log::warn!("{url} refused to go on at byte {there}, so it starts again");
      there = 0;
      response = self.send(client.get(url)).await?;
    }
    let status = response.status();
    if !status.is_success() {
      return Err(FetchError::status(url, status).into());
    }
    // A server that ignores the range sends the whole file.
    if status.as_u16() != 206 {
      there = 0;
    }
    let total = response
      .headers()
      .get(CONTENT_RANGE)
      .and_then(|value| total_of_range(value.to_str().ok()?))
      .or_else(|| Some(there + response.content_length()?))
      .unwrap_or(self.size)
      .max(self.size);
    progress(there, total);
    if there > 0 && there >= total {
      return Ok(());
    }

    let failed = |error| FetchError::Permanent(format!("write {}: {error}", path.display()));
    let mut output = tokio::fs::OpenOptions::new()
      .create(true)
      .write(true)
      .append(there > 0)
      .truncate(there == 0)
      .open(path)
      .await
      .map_err(failed)?;
    let received = self
      .receive(response, &mut output, there, total, progress)
      .await;
    // Also after a stop: the next download goes on from what is on the disk.
    output.flush().await.map_err(failed)?;
    received
  }

  async fn receive(
    &self,
    response: reqwest::Response,
    output: &mut tokio::fs::File,
    mut done: u64,
    total: u64,
    progress: &impl Fn(u64, u64),
  ) -> Result<(), Cut> {
    let mut stream = response.bytes_stream();
    loop {
      let next = tokio::select! {
        biased;
        () = self.cancel.cancelled() => return Err(Cut::Cancelled),
        next = timeout(STALL_TIMEOUT, stream.next()) => next,
      };
      let next =
        next.map_err(|_| FetchError::Transient(format!("no data for {STALL_TIMEOUT:?}")))?;
      let Some(chunk) = next else {
        return Ok(());
      };
      let chunk = chunk.map_err(|e| FetchError::Transient(format!("download chunk: {e}")))?;
      output
        .write_all(&chunk)
        .await
        .map_err(|e| FetchError::Permanent(format!("write {}: {e}", self.path.display())))?;
      done += chunk.len() as u64;
      progress(done, total);
    }
  }
}

/// Get `url` with its `size` in bytes into `path`, and go on with what is
/// there. `progress` hears the bytes that are there and the bytes in all.
///
/// The tries start again when one moved bytes: three cuts in a large file are
/// three faults, and no connection that never works.
pub async fn fetch(
  url: &str,
  size: u64,
  path: &Path,
  cancel: &CancellationToken,
  progress: impl Fn(u64, u64),
) -> Result<(), Stopped> {
  // A server refuses to go on at the end of a file.
  if size > 0 && length(path) == size {
    progress(size, size);
    return Ok(());
  }
  let transfer = Transfer {
    url,
    size,
    path,
    cancel,
  };
  let mut tries = 1;
  loop {
    let before = length(path);
    let error = match transfer.attempt(&progress).await {
      Ok(()) => return Ok(()),
      Err(Cut::Cancelled) => return Err(Stopped::Cancelled),
      Err(Cut::Error(error)) => error,
    };
    if length(path) > before {
      tries = 1;
    }
    let message = error.message();
    if !error.is_transient() {
      return Err(Stopped::Failed(message.to_string()));
    }
    let Some(delay) = retry_delay(tries) else {
      return Err(Stopped::Failed(format!(
        "download {url} failed after {MAX_ATTEMPTS} attempts: {message}"
      )));
    };
    log::warn!(
      "download {url} attempt {tries}/{MAX_ATTEMPTS} failed ({message}); again in {delay:?}"
    );
    tokio::select! {
      biased;
      () = cancel.cancelled() => return Err(Stopped::Cancelled),
      () = tokio::time::sleep(delay) => {}
    }
    tries += 1;
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use std::io::{Read, Write};
  use std::net::TcpListener;
  use std::sync::Mutex;
  use std::thread::JoinHandle;

  /// A server that answers one request. It gives the request back.
  fn serve_once(response: &'static str) -> (String, JoinHandle<String>) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let address = listener.local_addr().expect("address");
    let handle = std::thread::spawn(move || {
      let (mut stream, _) = listener.accept().expect("accept");
      let mut request = Vec::new();
      let mut byte = [0u8; 1];
      while !request.ends_with(b"\r\n\r\n") {
        stream.read_exact(&mut byte).expect("read request");
        request.push(byte[0]);
      }
      stream.write_all(response.as_bytes()).expect("answer");
      String::from_utf8_lossy(&request).to_lowercase()
    });
    (format!("http://{address}/a.zip"), handle)
  }

  async fn get(url: &str, before: &str) -> (Result<(), Stopped>, String, Vec<(u64, u64)>) {
    let folder = tempfile::tempdir().expect("folder");
    let path = folder.path().join("a.part");
    std::fs::write(&path, before).expect("part");
    let steps = Mutex::new(Vec::new());
    let result = fetch(url, 6, &path, &CancellationToken::new(), |done, total| {
      steps.lock().expect("steps").push((done, total));
    })
    .await;
    let text = std::fs::read_to_string(&path).expect("read");
    (result, text, steps.into_inner().expect("steps"))
  }

  #[tokio::test]
  async fn a_download_goes_on_where_it_stopped() {
    let (url, server) = serve_once(
      "HTTP/1.1 206 Partial Content\r\nContent-Length: 3\r\nContent-Range: bytes 3-5/6\r\nConnection: close\r\n\r\ndef",
    );
    let (result, text, steps) = get(&url, "abc").await;
    assert_eq!(result, Ok(()));
    assert!(server.join().expect("server").contains("range: bytes=3-"));
    assert_eq!(text, "abcdef");
    assert_eq!(steps.first(), Some(&(3, 6)));
    assert_eq!(steps.last(), Some(&(6, 6)));
  }

  #[tokio::test]
  async fn a_file_that_is_all_there_asks_no_server() {
    let (result, text, steps) = get("http://127.0.0.1:1/a.zip", "abcdef").await;
    assert_eq!(result, Ok(()));
    assert_eq!(text, "abcdef");
    assert_eq!(steps, [(6, 6)]);
  }

  #[tokio::test]
  async fn a_server_without_ranges_sends_all_of_it_again() {
    let (url, server) =
      serve_once("HTTP/1.1 200 OK\r\nContent-Length: 6\r\nConnection: close\r\n\r\nabcdef");
    let (result, text, _) = get(&url, "stale").await;
    assert_eq!(result, Ok(()));
    assert!(server.join().expect("server").contains("range: bytes=5-"));
    assert_eq!(text, "abcdef");
  }

  /// The server answers once, so a second try would not end well.
  #[tokio::test]
  async fn a_404_is_not_tried_again() {
    let (url, server) =
      serve_once("HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
    let (result, _, _) = get(&url, "").await;
    server.join().expect("server");
    let Err(Stopped::Failed(error)) = result else {
      panic!("{result:?}");
    };
    assert!(
      error.contains("404") && !error.contains("attempts"),
      "{error}"
    );
  }

  #[tokio::test]
  async fn a_stopped_download_asks_no_server() {
    let folder = tempfile::tempdir().expect("folder");
    let cancel = CancellationToken::new();
    cancel.cancel();
    let path = folder.path().join("a.part");
    let result = fetch("http://127.0.0.1:1/a.zip", 6, &path, &cancel, |_, _| {}).await;
    assert_eq!(result, Err(Stopped::Cancelled));
    assert!(!path.exists());
  }

  #[test]
  fn the_range_header_names_the_whole_size() {
    assert_eq!(total_of_range("bytes 3-5/6"), Some(6));
    assert_eq!(total_of_range("bytes 3-5/*"), None);
    assert_eq!(total_of_range("bytes"), None);
  }
}
