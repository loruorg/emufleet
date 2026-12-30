//! One-tap install of the EmuFleet MCP server into AI clients.
//!
//! Each supported client ([`clients::CLIENTS`]) keeps a global MCP config
//! file. Adding EmuFleet writes one entry named `emufleet` into that file:
//! the local URL with the bearer token where the client can send headers, or
//! the stdio bridge where it cannot ([`entry`]). Updating rewrites the entry
//! with the current port and token; removing deletes every entry that is
//! EmuFleet's, under any name.
//!
//! Every write edits the file in place and keeps everything else in it
//! ([`document`]). An entry that exists keeps every key but the ones that say
//! how to reach EmuFleet ([`entry::patch`]). Before each write, the file as it
//! was is kept beside it as `<name>.emufleet-backup`. A preview shows the
//! changed lines before a write, with the token hidden. A file that does not
//! parse aborts the operation with the file unchanged and a sentence that
//! names it. A missing file, and its folder, is created only for a client
//! that is installed.
//!
//! With "bridge for all clients" on, every client starts the stdio bridge, so
//! no file holds the token. A bridge in a place that goes away (a disk image,
//! a quarantined download, a temporary folder) is never written into a
//! client ([`bridge_problem`]).
//!
//! A token rotation, a port change and turning the API on rewrite every
//! client that has EmuFleet and is not current ([`refresh`]). Each change
//! emits `integrations-changed` with a [`Changed`].

mod clients;
mod document;
mod entry;
mod env;
pub mod examples;
pub mod offline;
mod preview;
mod write;
mod yaml_text;

#[cfg(test)]
mod safety_tests;
#[cfg(test)]
mod tests;

pub use clients::{Category, Transport};

use crate::api::{self, auth};
use crate::config::ConfigStore;
use crate::paths;
use clients::{CLIENTS, ClientSpec};
use document::{Document, Entry};
use entry::{SERVER_NAME, Target};
use env::ClientEnv;
pub use preview::{Action, Preview};
use serde::Serialize;
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use tauri::{AppHandle, Emitter, Manager};

pub const EVENT_CHANGED: &str = "integrations-changed";

/// What the screen shows for one client.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ClientStatus {
  pub id: String,
  pub name: String,
  pub category: Category,
  pub transport: Transport,
  /// The client's config folder exists.
  pub detected: bool,
  /// The file has an entry named `emufleet`, or one that points at the
  /// local server or the bridge.
  pub connected: bool,
  /// Every such entry has the current port and token, or the current bridge.
  pub current: bool,
  pub config_path: String,
  /// `config_path` with the home folder written as `~`.
  pub display_path: String,
  /// Why the file cannot be read or changed.
  pub error: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Reason {
  Token,
  Port,
  Enabled,
  /// The user chose whether clients use the stdio bridge.
  Bridge,
  /// The app started, maybe from a new place.
  Started,
  Added,
  Updated,
  Removed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Failure {
  pub id: String,
  pub name: String,
  pub error: String,
}

/// Payload of `integrations-changed`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Changed {
  pub reason: Reason,
  /// Ids of the clients whose file was written.
  pub updated: Vec<String>,
  pub failed: Vec<Failure>,
}

/// The answer to an add or an update.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Installed {
  pub client: ClientStatus,
  /// The local API was off, and this call turned it on.
  pub api_turned_on: bool,
  /// Why the local API is not running, such as a port in use.
  pub api_error: Option<String>,
}

/// The answer to "add to all detected".
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InstalledAll {
  pub clients: Vec<ClientStatus>,
  pub added: Vec<String>,
  pub failed: Vec<Failure>,
  pub api_turned_on: bool,
  pub api_error: Option<String>,
}

/// The answer to "remove from all".
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RemovedAll {
  pub clients: Vec<ClientStatus>,
  pub removed: Vec<String>,
  pub failed: Vec<Failure>,
}

/* -------------------------------------------------------------------------
 * File operations over an injected environment
 * ---------------------------------------------------------------------- */

/// OpenCode's newer layout keeps its servers one level down.
const OPENCODE_NESTED: &[&str] = &["mcp", "servers"];
/// fx still reads the key it used before `mcpServers`.
const FX_LEGACY: &[&str] = &["mcp"];

/// Every map a client may keep its servers in.
fn server_paths(spec: &ClientSpec) -> Vec<&'static [&'static str]> {
  match spec.id {
    "opencode" => vec![spec.servers, OPENCODE_NESTED],
    "fx" => vec![spec.servers, FX_LEGACY],
    _ => vec![spec.servers],
  }
}

fn is_opencode_server(value: &Value) -> bool {
  value
    .get("type")
    .and_then(Value::as_str)
    .is_some_and(|kind| kind == "local" || kind == "remote")
    || value.get("url").is_some()
    || value.get("command").is_some()
}

/// Whether `mcp.servers` is OpenCode's nested server map rather than a
/// server named `servers`.
fn opencode_nested(document: &Document) -> bool {
  document
    .value_at(OPENCODE_NESTED)
    .is_some_and(|servers| servers.is_object() && !is_opencode_server(&servers))
}

/// Where a new entry goes. OpenCode's goes in the nested map when the file
/// uses it and keeps no servers at the top of `mcp`. fx's goes under its old
/// key when the file still uses only that one: fx must not see both.
fn new_entry_path(document: &Document, spec: &ClientSpec) -> &'static [&'static str] {
  match spec.id {
    "opencode" => {
      let nested = opencode_nested(document);
      let flat = document
        .entries(&["mcp"])
        .into_iter()
        .any(|(name, value)| !(nested && name == "servers") && is_opencode_server(&value));
      if nested && !flat {
        OPENCODE_NESTED
      } else {
        spec.servers
      }
    }
    "fx"
      if document.value_at(spec.servers).is_none()
        && document.value_at(FX_LEGACY).is_some_and(|v| v.is_object()) =>
    {
      FX_LEGACY
    }
    _ => spec.servers,
  }
}

/// Every EmuFleet entry in the document, by map and name.
fn our_entries(
  document: &Document,
  spec: &ClientSpec,
  target: &Target,
) -> Vec<(&'static [&'static str], String, Value)> {
  let nested = spec.id == "opencode" && opencode_nested(document);
  server_paths(spec)
    .into_iter()
    .flat_map(|at| {
      document
        .entries(at)
        .into_iter()
        .filter(move |(name, _)| !(nested && at == spec.servers && name == "servers"))
        .map(move |(name, value)| (at, name, value))
    })
    .filter(|(_, name, value)| entry::is_ours(name, value, target))
    .collect()
}

fn unreadable(env: &ClientEnv, spec: &ClientSpec, path: &Path, detail: &str) -> String {
  let detail = detail.trim().trim_end_matches('.');
  format!(
    "{} is not valid {} ({detail}). EmuFleet did not change it.",
    env.display(path),
    spec.format.name()
  )
}

/// The parsed file. A missing file is an empty document.
fn parse_document(
  env: &ClientEnv,
  spec: &ClientSpec,
  path: &Path,
  text: Option<&str>,
) -> Result<Document, String> {
  Document::parse(text.unwrap_or_default(), spec.format)
    .map_err(|e| unreadable(env, spec, path, &e))
}

/// The text a document is saved as.
fn text_of(spec: &ClientSpec, document: &Document) -> Result<String, String> {
  let mut text = document.to_text()?;
  if spec.strict_json {
    text = document::strict_json(&text)?;
  }
  if !text.ends_with('\n') {
    text.push('\n');
  }
  Ok(text)
}

/// A change to one client's file, worked out and not yet made.
struct Planned {
  path: PathBuf,
  /// The file now; `None` when there is none.
  before: Option<String>,
  /// The file after; `None` deletes it.
  after: Option<String>,
  /// The file holds the token, before or after.
  secret: bool,
}

impl Planned {
  fn changes(&self) -> bool {
    self.before != self.after
  }

  /// Back up the file, then write or delete it.
  fn apply(&self, spec: &ClientSpec) -> Result<(), String> {
    if !self.changes() {
      return Ok(());
    }
    write::keep_backup(&self.path, self.secret || spec.private)?;
    match &self.after {
      Some(text) => {
        write::write_atomic(&self.path, text, self.secret || spec.private)?;
        if spec.private
          && let Some(dir) = self.path.parent()
        {
          write::restrict_dir(dir)?;
        }
      }
      None => std::fs::remove_file(&self.path)
        .map_err(|e| format!("Could not delete {}: {e}", self.path.display()))?,
    }
    Ok(())
  }
}

fn read_text(env: &ClientEnv, path: &Path) -> Result<Option<String>, String> {
  match std::fs::read_to_string(path) {
    Ok(text) => Ok(Some(text)),
    Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
    Err(e) => Err(format!("Could not read {}: {e}", env.display(path))),
  }
}

fn spec_of(id: &str) -> Result<&'static ClientSpec, String> {
  clients::spec(id).ok_or_else(|| format!("EmuFleet does not know the client \"{id}\"."))
}

/// What the client's file says about EmuFleet.
fn status_in(env: &ClientEnv, spec: &ClientSpec, target: &Target) -> ClientStatus {
  let path = clients::config_path(env, spec);
  let (connected, current, error) = match std::fs::read_to_string(&path) {
    Err(e) if e.kind() == std::io::ErrorKind::NotFound => (false, false, None),
    Err(e) => (
      false,
      false,
      Some(format!("Could not read {}: {e}", env.display(&path))),
    ),
    Ok(text) => match Document::parse(&text, spec.format) {
      Ok(document) => {
        let ours = our_entries(&document, spec, target);
        let stdio = target.stdio_for(spec);
        let current = !ours.is_empty()
          && ours
            .iter()
            .all(|(_, _, value)| entry::is_current(value, target, stdio));
        (!ours.is_empty(), current, None)
      }
      // A file that names EmuFleet but does not parse still has it.
      Err(e) => (
        text.contains(SERVER_NAME) || text.contains(&target.url()),
        false,
        Some(unreadable(env, spec, &path, &e)),
      ),
    },
  };
  ClientStatus {
    id: spec.id.to_string(),
    name: spec.name.to_string(),
    category: spec.category,
    transport: spec.transport,
    detected: clients::detected(env, spec),
    connected,
    current,
    config_path: path.display().to_string(),
    display_path: env.display(&path),
    error,
  }
}

fn list_in(env: &ClientEnv, target: &Target) -> Vec<ClientStatus> {
  CLIENTS
    .iter()
    .map(|spec| status_in(env, spec, target))
    .collect()
}

/// EmuFleet's entry, worked out: over every entry that is already
/// EmuFleet's, under the name it has and with the user's other keys kept, or
/// as a new `emufleet` entry.
fn plan_write(env: &ClientEnv, spec: &ClientSpec, target: &Target) -> Result<Planned, String> {
  let path = clients::config_path(env, spec);
  if !path.exists() && !clients::detected(env, spec) {
    return Err(format!("{} is not installed on this computer.", spec.name));
  }
  let entry = entry::entry_for(spec, target)?;
  let before = read_text(env, &path)?;
  let mut document = parse_document(env, spec, &path, before.as_deref())?;
  let shaped = |at: &[&str]| -> Entry {
    let mut entry = entry.clone();
    if at == OPENCODE_NESTED {
      // The nested layout turns a server on unless it says `disabled`.
      entry.retain(|(key, _)| *key != "enabled");
    }
    entry
  };
  let ours = our_entries(&document, spec, target);
  if ours.is_empty() {
    let at = new_entry_path(&document, spec);
    document.set_entry(at, SERVER_NAME, &shaped(at))?;
  } else {
    for (at, name, old) in &ours {
      match old {
        Value::Object(_) => document.patch_entry(at, name, &entry::patch(old, &shaped(at)))?,
        _ => document.set_entry(at, name, &shaped(at))?,
      }
    }
  }
  let secret = entry::holds_token(spec, target)
    || before
      .as_deref()
      .zip(target.token.as_deref())
      .is_some_and(|(text, token)| text.contains(token));
  Ok(Planned {
    path,
    before,
    after: Some(text_of(spec, &document)?),
    secret,
  })
}

fn write_in(env: &ClientEnv, spec: &ClientSpec, target: &Target) -> Result<(), String> {
  plan_write(env, spec, target)?.apply(spec)
}

fn add_in(env: &ClientEnv, id: &str, target: &Target) -> Result<ClientStatus, String> {
  let spec = spec_of(id)?;
  write_in(env, spec, target)?;
  Ok(status_in(env, spec, target))
}

fn update_in(env: &ClientEnv, id: &str, target: &Target) -> Result<ClientStatus, String> {
  let spec = spec_of(id)?;
  let status = status_in(env, spec, target);
  if let Some(error) = status.error {
    return Err(error);
  }
  if !status.connected {
    return Err(format!("{} does not have EmuFleet yet.", spec.name));
  }
  write_in(env, spec, target)?;
  Ok(status_in(env, spec, target))
}

/// Every EmuFleet entry deleted, worked out. A file with none stays as it is.
fn plan_remove(env: &ClientEnv, spec: &ClientSpec, target: &Target) -> Result<Planned, String> {
  let path = clients::config_path(env, spec);
  let before = read_text(env, &path)?;
  let unchanged = |before: Option<String>| Planned {
    path: path.clone(),
    after: before.clone(),
    before,
    secret: false,
  };
  let Some(text) = before.as_deref() else {
    return Ok(unchanged(None));
  };
  let mut document = parse_document(env, spec, &path, Some(text))?;
  let ours = our_entries(&document, spec, target);
  if ours.is_empty() {
    return Ok(unchanged(before));
  }
  for at in server_paths(spec) {
    let names: Vec<String> = ours
      .iter()
      .filter(|(map, ..)| *map == at)
      .map(|(_, name, _)| name.clone())
      .collect();
    document.remove_entries(at, &names);
  }
  let after = if spec.own_file && is_empty_shell(&document, spec) {
    None
  } else {
    Some(text_of(spec, &document)?)
  };
  let secret = target
    .token
    .as_deref()
    .is_some_and(|token| text.contains(token));
  Ok(Planned {
    path,
    before,
    after,
    secret,
  })
}

fn remove_in(env: &ClientEnv, id: &str, target: &Target) -> Result<ClientStatus, String> {
  let spec = spec_of(id)?;
  plan_remove(env, spec, target)?.apply(spec)?;
  Ok(status_in(env, spec, target))
}

/// Remove EmuFleet from every client that has it.
fn remove_all_in(env: &ClientEnv, target: &Target) -> (Vec<String>, Vec<Failure>) {
  let mut removed = Vec::new();
  let mut failed = Vec::new();
  for spec in CLIENTS {
    if !status_in(env, spec, target).connected {
      continue;
    }
    match plan_remove(env, spec, target).and_then(|planned| planned.apply(spec)) {
      Ok(()) => removed.push(spec.id.to_string()),
      Err(error) => failed.push(Failure {
        id: spec.id.to_string(),
        name: spec.name.to_string(),
        error,
      }),
    }
  }
  (removed, failed)
}

/// The clients an action changes, each with its changed lines.
fn preview_in(
  env: &ClientEnv,
  action: Action,
  id: Option<&str>,
  target: &Target,
) -> Result<Vec<Preview>, String> {
  let one = |id: Option<&str>| -> Result<&'static ClientSpec, String> {
    spec_of(id.ok_or("Name the client to preview.")?)
  };
  let specs: Vec<&'static ClientSpec> = match action {
    Action::Add | Action::Update | Action::Remove => vec![one(id)?],
    Action::AddAll => CLIENTS
      .iter()
      .filter(|spec| {
        let status = status_in(env, spec, target);
        status.detected && !(status.connected && status.current)
      })
      .collect(),
    Action::RemoveAll => CLIENTS
      .iter()
      .filter(|spec| status_in(env, spec, target).connected)
      .collect(),
  };
  let mut previews = Vec::new();
  for spec in specs {
    let planned = match action {
      Action::Remove | Action::RemoveAll => plan_remove(env, spec, target),
      _ => plan_write(env, spec, target),
    };
    previews.push(match planned {
      Ok(planned) => preview::of(
        spec,
        &env.display(&planned.path),
        planned.before.as_deref(),
        planned.after.as_deref(),
        target.token.as_deref(),
      ),
      Err(error) => Preview::failed(spec, &env.display(&clients::config_path(env, spec)), error),
    });
  }
  Ok(previews)
}

/// Whether a file holds nothing but an empty server map.
fn is_empty_shell(document: &Document, spec: &ClientSpec) -> bool {
  match document.value_at(&[]) {
    Some(Value::Object(root)) => root.iter().all(|(key, value)| {
      spec.servers.first() == Some(&key.as_str())
        && value.as_object().is_some_and(serde_json::Map::is_empty)
    }),
    _ => false,
  }
}

/// Rewrite every client that has EmuFleet and is not current. Returns the
/// ids written and the clients that failed.
fn refresh_in(env: &ClientEnv, target: &Target) -> (Vec<String>, Vec<Failure>) {
  let mut updated = Vec::new();
  let mut failed = Vec::new();
  for spec in CLIENTS {
    let status = status_in(env, spec, target);
    if !status.connected || status.current {
      continue;
    }
    // A bridge in a place that goes away is not written over a lasting one.
    if target.stdio_for(spec) && target.bridge_problem.is_some() {
      continue;
    }
    match write_in(env, spec, target) {
      Ok(()) => updated.push(spec.id.to_string()),
      Err(error) => {
        ::log::warn!("could not update MCP client {}: {error}", spec.id);
        failed.push(Failure {
          id: spec.id.to_string(),
          name: spec.name.to_string(),
          error,
        });
      }
    }
  }
  (updated, failed)
}

/// Add to every installed client that does not have a current entry.
fn add_all_in(env: &ClientEnv, target: &Target) -> (Vec<String>, Vec<Failure>) {
  let mut added = Vec::new();
  let mut failed = Vec::new();
  for spec in CLIENTS {
    let status = status_in(env, spec, target);
    if !status.detected || (status.connected && status.current) {
      continue;
    }
    match write_in(env, spec, target) {
      Ok(()) => added.push(spec.id.to_string()),
      Err(error) => failed.push(Failure {
        id: spec.id.to_string(),
        name: spec.name.to_string(),
        error,
      }),
    }
  }
  (added, failed)
}

/* -------------------------------------------------------------------------
 * The app side
 * ---------------------------------------------------------------------- */

/// One file operation at a time: two writes to `~/.claude.json` must not
/// interleave.
static LOCK: Mutex<()> = Mutex::new(());

/// The current port, token and bridge.
fn target(app: &AppHandle) -> Target {
  let status = api::status(app);
  let (command, args) = match (status.bridge_path, status.app_path) {
    (Some(bridge), _) => (bridge, Vec::new()),
    (None, Some(app_path)) => (app_path, vec!["--mcp-stdio".to_string()]),
    (None, None) => ("emufleet".to_string(), vec!["--mcp-stdio".to_string()]),
  };
  Target {
    port: status.port,
    token: auth::read_token(&paths::api_token_file()),
    bridge_problem: bridge_problem(Path::new(&command)),
    command,
    args,
    bridge_only: status.clients_use_bridge,
  }
}

const TEMPORARY_BRIDGE: &str = "EmuFleet runs from a temporary place, such as a disk image or a \
download the system keeps apart, so an AI client could not start it later. Move EmuFleet to the \
Applications folder, open it from there, and try again.";

/// Why a client must not start the bridge at `path`: macOS runs a quarantined
/// download from a random folder (App Translocation), a disk image goes away
/// when it is ejected, and a temporary folder is cleaned.
fn bridge_problem(path: &Path) -> Option<String> {
  let text = path.to_string_lossy();
  let translocated = text.contains("/AppTranslocation/");
  let temporary = path.starts_with(std::env::temp_dir()) || text.contains("/.mount_");
  let disk_image =
    cfg!(target_os = "macos") && path.starts_with("/Volumes") && read_only_volume(path);
  (translocated || temporary || disk_image).then(|| TEMPORARY_BRIDGE.to_string())
}

/// True when the folder that holds the app cannot take a file because its
/// volume is read-only, as a mounted disk image is.
fn read_only_volume(path: &Path) -> bool {
  let holder = path
    .ancestors()
    .find(|dir| dir.extension().is_some_and(|ext| ext == "app"))
    .and_then(Path::parent)
    .or_else(|| path.parent());
  let Some(dir) = holder else {
    return false;
  };
  let probe = dir.join(format!(".emufleet-probe-{}", std::process::id()));
  match std::fs::OpenOptions::new()
    .write(true)
    .create_new(true)
    .open(&probe)
  {
    Ok(_) => {
      let _ = std::fs::remove_file(&probe);
      false
    }
    Err(e) => e.kind() == std::io::ErrorKind::ReadOnlyFilesystem,
  }
}

/// Run `work` off the async runtime, under the lock, over the process
/// environment.
async fn blocking<T: Send + 'static>(
  work: impl FnOnce(&ClientEnv) -> T + Send + 'static,
) -> Result<T, String> {
  tauri::async_runtime::spawn_blocking(move || {
    let _guard = LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let env = ClientEnv::from_process().ok_or("The home folder is not available.")?;
    Ok(work(&env))
  })
  .await
  .map_err(|e| e.to_string())?
}

fn emit(app: &AppHandle, reason: Reason, updated: Vec<String>, failed: Vec<Failure>) {
  let _ = app.emit(
    EVENT_CHANGED,
    Changed {
      reason,
      updated,
      failed,
    },
  );
}

/// Turn the API on when it is off, and make sure a token exists. Returns
/// whether it was turned on.
async fn ensure_api(app: &AppHandle) -> Result<bool, String> {
  if app.state::<ConfigStore>().get().api.enabled {
    api::reveal_token(app)?;
    return Ok(false);
  }
  api::set_enabled(app, true).await;
  api::reveal_token(app)?;
  // Clients added earlier pick up a token made by this start.
  refresh(app, Reason::Enabled).await;
  Ok(true)
}

fn api_error(app: &AppHandle) -> Option<String> {
  let status = api::status(app);
  if status.running {
    None
  } else {
    status
      .error
      .or_else(|| Some("The local API is not running.".to_string()))
  }
}

pub async fn list(app: &AppHandle) -> Result<Vec<ClientStatus>, String> {
  let target = target(app);
  blocking(move |env| list_in(env, &target)).await
}

pub async fn add(app: &AppHandle, id: String) -> Result<Installed, String> {
  spec_of(&id)?;
  let api_turned_on = ensure_api(app).await?;
  let target = target(app);
  let client = blocking(move |env| add_in(env, &id, &target)).await??;
  emit(app, Reason::Added, vec![client.id.clone()], Vec::new());
  Ok(Installed {
    client,
    api_turned_on,
    api_error: api_error(app),
  })
}

pub async fn add_all(app: &AppHandle) -> Result<InstalledAll, String> {
  let api_turned_on = ensure_api(app).await?;
  let target = target(app);
  let (added, failed, clients) = blocking(move |env| {
    let (added, failed) = add_all_in(env, &target);
    (added, failed, list_in(env, &target))
  })
  .await?;
  emit(app, Reason::Added, added.clone(), failed.clone());
  Ok(InstalledAll {
    clients,
    added,
    failed,
    api_turned_on,
    api_error: api_error(app),
  })
}

pub async fn update(app: &AppHandle, id: String) -> Result<Installed, String> {
  spec_of(&id)?;
  let api_turned_on = ensure_api(app).await?;
  let target = target(app);
  let client = blocking(move |env| update_in(env, &id, &target)).await??;
  emit(app, Reason::Updated, vec![client.id.clone()], Vec::new());
  Ok(Installed {
    client,
    api_turned_on,
    api_error: api_error(app),
  })
}

/// Remove EmuFleet from every client that has it.
pub async fn remove_all(app: &AppHandle) -> Result<RemovedAll, String> {
  let target = target(app);
  let (removed, failed, clients) = blocking(move |env| {
    let (removed, failed) = remove_all_in(env, &target);
    (removed, failed, list_in(env, &target))
  })
  .await?;
  emit(app, Reason::Removed, removed.clone(), failed.clone());
  Ok(RemovedAll {
    clients,
    removed,
    failed,
  })
}

/// The changed lines an action would write, client by client, with the token
/// hidden. Writes nothing but the API token, made when there is none, so an
/// add can show its lines.
pub async fn preview(
  app: &AppHandle,
  action: Action,
  id: Option<String>,
) -> Result<Vec<Preview>, String> {
  if matches!(action, Action::Add | Action::AddAll | Action::Update) {
    api::reveal_token(app)?;
  }
  let target = target(app);
  blocking(move |env| preview_in(env, action, id.as_deref(), &target)).await?
}

pub async fn remove(app: &AppHandle, id: String) -> Result<ClientStatus, String> {
  spec_of(&id)?;
  let target = target(app);
  let client = blocking(move |env| remove_in(env, &id, &target)).await??;
  emit(app, Reason::Removed, vec![client.id.clone()], Vec::new());
  Ok(client)
}

/// At app start, bring every client that has EmuFleet up to this app's
/// bridge path, port and token: the app may have moved since the last run.
pub fn refresh_at_start(app: &AppHandle) {
  let app = app.clone();
  tauri::async_runtime::spawn(async move { refresh(&app, Reason::Started).await });
}

/// Bring every client that has EmuFleet up to the current port, token and
/// bridge, after one of them changed. Never fails: a client that cannot be
/// written is reported in the event.
pub async fn refresh(app: &AppHandle, reason: Reason) {
  let target = target(app);
  match blocking(move |env| refresh_in(env, &target)).await {
    Ok((updated, failed)) => {
      if !updated.is_empty() {
        ::log::info!("updated EmuFleet in MCP clients: {}", updated.join(", "));
      }
      emit(app, reason, updated, failed);
    }
    Err(e) => ::log::warn!("MCP client update skipped: {e}"),
  }
}
