//! The examples screen's two backend helpers: a read-only request to the
//! local API, and the OpenAPI document saved as a file.
//!
//! The webview cannot call the local API itself: the server refuses a
//! browser `Origin` and sends no CORS headers. So "Try it" goes through here.

use serde::Serialize;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// Bodies longer than this are cut for the screen.
const BODY_LIMIT: usize = 64 * 1024;
const TIMEOUT: Duration = Duration::from_secs(10);
const OPENAPI_FILE: &str = "emufleet-openapi";

/// What one tried request answered.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Tried {
  pub status: u16,
  pub ms: u64,
  /// Pretty-printed when it is JSON.
  pub body: String,
  pub truncated: bool,
}

/// Only GET, only under `/v1/`, only this server.
pub fn check_path(path: &str) -> Result<(), String> {
  let allowed = path.starts_with("/v1/")
    && !path.contains("..")
    && !path.contains('#')
    && path
      .chars()
      .all(|c| c.is_ascii_graphic() && c != '\\' && c != '@');
  if allowed {
    Ok(())
  } else {
    Err(format!("{path} is not a path of the local API."))
  }
}

/// `body` for the screen: JSON pretty-printed, cut at [`BODY_LIMIT`] on a
/// character boundary.
pub fn shape_body(body: &str) -> (String, bool) {
  let pretty = serde_json::from_str::<serde_json::Value>(body)
    .ok()
    .and_then(|value| serde_json::to_string_pretty(&value).ok())
    .unwrap_or_else(|| body.to_string());
  if pretty.len() <= BODY_LIMIT {
    return (pretty, false);
  }
  let mut end = BODY_LIMIT;
  while !pretty.is_char_boundary(end) {
    end -= 1;
  }
  (pretty[..end].to_string(), true)
}

/// Send `GET <path>` to the local API on `port` with `token`.
pub async fn try_get(port: u16, token: &str, path: &str) -> Result<Tried, String> {
  check_path(path)?;
  let client = reqwest::Client::builder()
    .no_proxy()
    .timeout(TIMEOUT)
    .build()
    .map_err(|e| format!("Could not make an HTTP client: {e}"))?;
  let started = Instant::now();
  let response = client
    .get(format!("http://127.0.0.1:{port}{path}"))
    .bearer_auth(token)
    .send()
    .await
    .map_err(|e| format!("The local API did not answer: {e}"))?;
  let status = response.status().as_u16();
  let text = response
    .text()
    .await
    .map_err(|e| format!("Could not read the answer: {e}"))?;
  let ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
  let (body, truncated) = shape_body(&text);
  Ok(Tried {
    status,
    ms,
    body,
    truncated,
  })
}

/// The first free `emufleet-openapi.json`, `emufleet-openapi-2.json`, ... in
/// `dir`.
fn free_name(dir: &Path) -> PathBuf {
  let first = dir.join(format!("{OPENAPI_FILE}.json"));
  if !first.exists() {
    return first;
  }
  (2..)
    .map(|n| dir.join(format!("{OPENAPI_FILE}-{n}.json")))
    .find(|path| !path.exists())
    .unwrap_or(first)
}

/// Write the OpenAPI document for `port` into `dir` under a free name.
pub fn save_openapi_in(dir: &Path, port: u16) -> Result<PathBuf, String> {
  let document = crate::api::rest::openapi_document(port);
  let text = serde_json::to_string_pretty(&document).map_err(|e| e.to_string())?;
  std::fs::create_dir_all(dir).map_err(|e| format!("Could not open {}: {e}", dir.display()))?;
  let path = free_name(dir);
  std::fs::write(&path, text + "\n")
    .map_err(|e| format!("Could not write {}: {e}", path.display()))?;
  Ok(path)
}

/// The Downloads folder, else the home folder.
pub fn downloads_dir() -> Result<PathBuf, String> {
  dirs::download_dir()
    .or_else(std::env::home_dir)
    .ok_or_else(|| "No Downloads folder was found.".to_string())
}
