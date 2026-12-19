//! Route commands: the library, import and export, checks, and which device
//! uses which route. Every one is listed in `src/types/egress.ts`. The work
//! is in [`crate::egress::service`].
//!
//! No reply carries a password, key or share link, except `egress_export`,
//! whose whole purpose is a file the user keeps.

use crate::device::DeviceStore;
use crate::egress::model::{
  CoreStatus, DeviceRoute, EgressError, EgressErrorKind, EgressLibrary, ExportFormat,
  ImportPreview, ImportResult, ProxyEntry, ProxyInput, ProxyProtocol, RouteCheck, RouteEntry,
};
use crate::egress::service;
use std::collections::BTreeSet;
use tauri::State;

#[tauri::command]
pub async fn egress_library() -> Result<EgressLibrary, EgressError> {
  Ok(service::library_view())
}

#[tauri::command]
pub async fn egress_save_proxy(input: ProxyInput) -> Result<ProxyEntry, EgressError> {
  service::save_proxy(input).await
}

#[tauri::command]
pub async fn egress_update(
  id: String,
  name: Option<String>,
  tags: Option<Vec<String>>,
) -> Result<RouteEntry, EgressError> {
  service::rename(&id, name.as_deref(), tags.as_deref())
}

/// Refused with kind `assigned` while a device uses the route.
#[tauri::command]
pub async fn egress_delete(id: String, devices: State<'_, DeviceStore>) -> Result<(), EgressError> {
  let fleet = devices.list();
  let known: BTreeSet<String> = fleet.iter().map(|device| device.id.clone()).collect();
  service::delete(&id, &known, |device_id| {
    fleet
      .iter()
      .find(|device| device.id == device_id)
      .map_or_else(
        || device_id.to_string(),
        |device| device.display_name.clone(),
      )
  })
}

#[tauri::command]
pub async fn egress_import_preview(
  text: String,
  default_protocol: Option<ProxyProtocol>,
) -> Result<ImportPreview, EgressError> {
  Ok(service::preview(&text, default_protocol))
}

/// Parses `text` again and saves the items on `lines`.
#[tauri::command]
pub async fn egress_import_commit(
  text: String,
  lines: Vec<usize>,
  default_protocol: Option<ProxyProtocol>,
) -> Result<ImportResult, EgressError> {
  service::commit(&text, &lines, default_protocol)
}

/// `ids: null` exports every route. The text holds passwords and keys.
#[tauri::command]
pub async fn egress_export(
  ids: Option<Vec<String>>,
  format: ExportFormat,
) -> Result<String, EgressError> {
  service::export(ids.as_deref(), format)
}

/// The text of a file dropped on the import screen (4 MB at most).
#[tauri::command]
pub async fn egress_read_import_file(path: String) -> Result<String, EgressError> {
  tauri::async_runtime::spawn_blocking(move || service::import_file(std::path::Path::new(&path)))
    .await
    .map_err(|e| EgressError::storage(e.to_string()))?
}

/// Writes the export to `path`, chosen in a save dialog, owner-only.
#[tauri::command]
pub async fn egress_export_file(
  path: String,
  ids: Option<Vec<String>>,
  format: ExportFormat,
) -> Result<(), EgressError> {
  tauri::async_runtime::spawn_blocking(move || {
    service::export_file(std::path::Path::new(&path), ids.as_deref(), format)
  })
  .await
  .map_err(|e| EgressError::storage(e.to_string()))?
}

#[tauri::command]
pub async fn egress_check(
  id: String,
  devices: State<'_, DeviceStore>,
) -> Result<RouteCheck, EgressError> {
  service::check(&id, &devices.list()).await
}

#[tauri::command]
pub async fn egress_check_history(id: String) -> Result<Vec<RouteCheck>, EgressError> {
  service::history(&id)
}

/// `routeId: null` sends the device direct again.
#[tauri::command]
pub async fn egress_assign(
  device_id: String,
  route_id: Option<String>,
  devices: State<'_, DeviceStore>,
) -> Result<DeviceRoute, EgressError> {
  let device = devices.get(&device_id).ok_or_else(|| {
    EgressError::new(
      EgressErrorKind::NotFound,
      "That device is not in the catalog. It may have been deleted.",
    )
  })?;
  service::assign(&device, route_id.as_deref()).await
}

#[tauri::command]
pub async fn egress_device_route(device_id: String) -> Result<DeviceRoute, EgressError> {
  Ok(service::device_route(&device_id))
}

#[tauri::command]
pub async fn egress_core_status() -> Result<CoreStatus, EgressError> {
  Ok(service::core_status())
}

/// Downloads the Xray core. Progress arrives as `egress-core-progress`.
#[tauri::command]
pub async fn egress_core_install() -> Result<CoreStatus, EgressError> {
  service::core_install().await
}

#[cfg(test)]
mod tests {
  /// Every command `src/types/egress.ts` names exists here, and is in the
  /// handler list.
  #[test]
  fn every_contract_command_is_registered() {
    let contract = include_str!("../../../src/types/egress.ts");
    let commands = include_str!("egress.rs");
    let handlers = include_str!("../lib.rs");
    let names: Vec<&str> = contract
      .lines()
      .filter_map(|line| line.trim().strip_prefix("* - `egress_"))
      .filter_map(|rest| rest.split(['`', '(']).next())
      .collect();
    assert_eq!(names.len(), 15, "{names:?}");
    for name in names {
      let full = format!("egress_{name}");
      assert!(
        commands.contains(&format!("pub async fn {full}(")),
        "{full} is not a command"
      );
      assert!(
        handlers.contains(&format!("commands::{full},")),
        "{full} is not in the handler list"
      );
    }
  }
}
