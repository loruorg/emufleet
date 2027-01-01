//! The operations that the commands and the local API call.

use super::check;
use super::events;
use super::library::{self as store, LibraryFile};
use super::locate;
use super::model::{
  CoreProgress, CoreStatus, EgressError, EgressErrorKind, EgressLibrary, ExportFormat,
  ImportPreview, ImportResult, ProxyEntry, ProxyInput, ProxyProtocol, RouteCheck, RouteEntry,
};
use super::runtime::RouteDialer;
use super::upstream::Dialer;
use super::{library, runtime};
use crate::phones::store::Exit;
use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock};

fn data_root() -> PathBuf {
  crate::paths::config_dir()
}

// ---------------------------------------------------------------------------
// Library
// ---------------------------------------------------------------------------

pub fn library_view() -> EgressLibrary {
  library().read(LibraryFile::library)
}

pub async fn save_proxy(input: ProxyInput) -> Result<ProxyEntry, EgressError> {
  let (entry, changed) = library().update(|lib| lib.save_proxy(&input, &store::now()))?;
  if changed {
    let upstream = library().read(|lib| lib.find(&entry.id).map(|route| route.upstream()));
    if let Some(upstream) = upstream {
      runtime().rebuild(&entry.id, &upstream, &data_root()).await;
    }
  }
  events::changed();
  Ok(entry)
}

pub fn rename(
  id: &str,
  name: Option<&str>,
  tags: Option<&[String]>,
) -> Result<RouteEntry, EgressError> {
  let entry = library().update(|lib| lib.rename(id, name, tags, &store::now()))?;
  events::changed();
  Ok(entry)
}

/// Delete a route. Refused while `users` go through it.
pub fn delete(id: &str, users: &[String]) -> Result<(), EgressError> {
  library().update(|lib| lib.delete(id, users))?;
  events::changed();
  Ok(())
}

pub fn preview(text: &str, default_protocol: Option<ProxyProtocol>) -> ImportPreview {
  library().read(|lib| lib.preview(text, default_protocol.unwrap_or(ProxyProtocol::Http)))
}

/// Save the chosen import lines, and check each new route in the background.
pub fn commit(
  text: &str,
  lines: &[usize],
  default_protocol: Option<ProxyProtocol>,
) -> Result<ImportResult, EgressError> {
  let result = library().update(|lib| {
    Ok(lib.commit(
      text,
      lines,
      default_protocol.unwrap_or(ProxyProtocol::Http),
      &store::now(),
    ))
  })?;
  if result.added > 0 {
    events::changed();
    check_soon(result.ids.clone());
  }
  Ok(result)
}

pub fn export(ids: Option<&[String]>, format: ExportFormat) -> Result<String, EgressError> {
  library().read(|lib| lib.export(ids, format))
}

/// The longest file an import reads: larger is not a list of routes.
pub const IMPORT_FILE_MAX_BYTES: u64 = 4 * 1024 * 1024;

/// The text of a file dropped on the import screen.
pub fn import_file(path: &std::path::Path) -> Result<String, EgressError> {
  let name = path.file_name().map_or_else(
    || path.display().to_string(),
    |name| name.to_string_lossy().into_owned(),
  );
  let meta = std::fs::metadata(path)
    .map_err(|e| EgressError::invalid(format!("{name} could not be read: {e}.")))?;
  if !meta.is_file() {
    return Err(EgressError::invalid(format!("{name} is not a file.")));
  }
  if meta.len() > IMPORT_FILE_MAX_BYTES {
    return Err(EgressError::invalid(format!(
      "{name} is larger than 4 MB, so it is not a list of routes."
    )));
  }
  let bytes = std::fs::read(path)
    .map_err(|e| EgressError::invalid(format!("{name} could not be read: {e}.")))?;
  Ok(String::from_utf8_lossy(&bytes).into_owned())
}

/// Write the export to `path`, a file the user chose in a save dialog. It
/// holds passwords and keys, so it is readable by its owner only.
pub fn export_file(
  path: &std::path::Path,
  ids: Option<&[String]>,
  format: ExportFormat,
) -> Result<(), EgressError> {
  if !path.is_absolute() {
    return Err(EgressError::invalid(
      "The export needs an absolute file path.",
    ));
  }
  let text = export(ids, format)?;
  store::write_private(path, text.as_bytes())
    .map_err(|e| EgressError::storage(format!("Could not write {}: {e}", path.display())))
}

pub fn history(id: &str) -> Result<Vec<RouteCheck>, EgressError> {
  library().read(|lib| {
    lib.require(id)?;
    Ok(lib.history.get(id).cloned().unwrap_or_default())
  })
}

/// The dialer for a question about a route: the live one when something uses
/// it, else one for the question, which has to be closed.
fn dialer_for(id: &str) -> Result<(Arc<RouteDialer>, bool), EgressError> {
  let upstream = library().read(|lib| lib.require(id).map(|route| route.upstream()))?;
  match runtime().route_dialer(id) {
    Some(dialer) if dialer.upstream() == &upstream => Ok((dialer, false)),
    _ => Ok((Arc::new(RouteDialer::new(upstream, &data_root())), true)),
  }
}

/// Where the traffic of a route leaves, or that of this computer. A failure is
/// a sentence.
pub async fn locate(id: Option<&str>) -> Result<Exit, String> {
  let Some(id) = id else {
    return locate::run(&locate::Direct).await;
  };
  let (dialer, is_own) = dialer_for(id).map_err(|error| error.message)?;
  let found = locate::run(dialer.as_ref()).await;
  if is_own {
    dialer.close();
  }
  found
}

/// Check a route. The result is written to disk a moment later, with the
/// other checks of a "Check all" run.
pub async fn check(id: &str) -> Result<RouteCheck, EgressError> {
  let (dialer, is_own) = dialer_for(id)?;
  let result = check::run(dialer.as_ref()).await;
  if is_own {
    dialer.close();
  }
  library().update_soon(|lib| lib.record_check(id, &result));
  if result.ok {
    runtime().mark_proven(id);
  }
  events::changed();
  Ok(result)
}

/// Routes with a background check running now.
fn checking() -> std::sync::MutexGuard<'static, HashSet<String>> {
  static CHECKING: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
  CHECKING
    .get_or_init(Mutex::default)
    .lock()
    .unwrap_or_else(|p| p.into_inner())
}

/// Check routes in the background after an import, one after another. A route
/// already being checked is skipped.
fn check_soon(ids: impl IntoIterator<Item = String>) {
  let ids: Vec<String> = {
    let mut running = checking();
    ids
      .into_iter()
      .filter(|id| running.insert(id.clone()))
      .collect()
  };
  if ids.is_empty() {
    return;
  }
  tauri::async_runtime::spawn(async move {
    for id in ids {
      if let Err(error) = check(&id).await {
        log::debug!("background check of route {id}: {error}");
      }
      checking().remove(&id);
    }
  });
}

pub fn core_status() -> CoreStatus {
  let version = crate::tunnel::core_version(&data_root());
  CoreStatus {
    installed: version.is_some(),
    version,
    needed: library().read(LibraryFile::needs_core),
  }
}

pub async fn core_install() -> Result<CoreStatus, EgressError> {
  crate::tunnel::install_core(&data_root(), |received, total| {
    events::core_progress(CoreProgress { received, total });
  })
  .await
  .map_err(|e| EgressError::new(EgressErrorKind::Core, e.message))?;
  let status = core_status();
  events::changed();
  Ok(status)
}

/// Close every gateway and write the pending checks, for app exit.
pub fn release_all() {
  library().flush();
  let closed = runtime().release_all();
  if closed > 0 {
    log::info!("closed {closed} gateway(s)");
  }
}
