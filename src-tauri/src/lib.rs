mod adb;
mod api;
mod apps;
mod avd;
mod avd_manager;
mod capture;
mod catalog;
mod cli;
mod commands;
mod compat;
mod config;
mod console;
mod device;
mod devsettings;
mod eco;
mod eggs;
mod egress;
mod emulator;
mod extras;
mod fingerprint;
mod fleet;
mod folder;
mod grpc;
mod hostcheck;
mod integrations;
mod keymap;
mod lifecycle;
mod logs;
mod macros;
mod nettools;
mod paths;
mod runtime;
mod sdk;
mod snapshot;
mod store;
mod stream;
mod tunnel;
mod updater;
mod vmstate;
mod widgets;
mod windows;

use crate::config::ConfigStore;
use crate::device::DeviceStore;
use crate::devsettings::SettingsStore;
use crate::emulator::EmulatorStore;
use tauri::Manager;

/// Entry point of the `emufleet-mcp` stdio bridge. Opens no window.
pub fn mcp_stdio_bridge() -> std::process::ExitCode {
  api::bridge::run()
}

/// Entry point of the `emufleet-mcp` binary, which packages also link as
/// `emufleet`: a command, the bridge for an AI client, or a start of the app.
pub fn console() -> std::process::ExitCode {
  let argv: Vec<String> = std::env::args().collect();
  let terminal = std::io::IsTerminal::is_terminal(&std::io::stdin());
  match cli::console(&argv, terminal) {
    cli::Console::Bridge => mcp_stdio_bridge(),
    cli::Console::Command => cli::run(&argv),
    cli::Console::App => cli::open_app(&argv),
  }
}

/// Run the command that the app's own command line names, if it names one.
pub fn command() -> Option<std::process::ExitCode> {
  let argv: Vec<String> = std::env::args().collect();
  cli::wants(&argv).then(|| cli::run(&argv))
}

/// The largest app log file, in bytes.
const LOG_FILE_BYTES: u128 = 5 * 1024 * 1024;
/// How many full app log files are kept beside the current one.
const LOG_FILES_KEPT: usize = 3;

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
  // Must precede every other path lookup: it decides which root this session
  // uses, adopting the pre-rename `voidhum` tree when one is still there.
  paths::migrate_legacy_root();

  let devices_dir = paths::devices_dir();
  let device_store = DeviceStore::new(devices_dir);
  let emulator_store = EmulatorStore::new();
  let config_store = ConfigStore::load();

  let builder = tauri::Builder::default()
    .plugin(
      // Info, and a file large enough to keep a failed boot: the default kept
      // 40 kB at TRACE, which a single boot failure filled in seconds.
      tauri_plugin_log::Builder::new()
        .level(log::LevelFilter::Info)
        .max_file_size(LOG_FILE_BYTES)
        .rotation_strategy(tauri_plugin_log::RotationStrategy::KeepSome(LOG_FILES_KEPT))
        .build(),
    )
    // A second launch opens the windows its command line names, or brings
    // the running app's main window to the front.
    .plugin(tauri_plugin_single_instance::init(|app, argv, _cwd| {
      if !api::apply_args(app, &argv) && !windows::open_from_args(app, &argv) {
        lifecycle::quit::show_window(app);
      }
    }))
    .plugin(tauri_plugin_dialog::init())
    .plugin(tauri_plugin_opener::init())
    .plugin(tauri_plugin_clipboard_manager::init())
    .plugin(tauri_plugin_updater::Builder::new().build());

  #[cfg(all(target_os = "macos", debug_assertions, feature = "webdriver-e2e"))]
  let builder = if std::env::var("TAURI_WEBVIEW_AUTOMATION").as_deref() == Ok("true") {
    builder.plugin(tauri_plugin_webdriver_automation::init())
  } else {
    builder
  };

  let app = builder
    .manage(device_store)
    .manage(emulator_store)
    .manage(config_store)
    // Per-device locale, timezone and writable-system. Writes
    // `device-settings.json` beside `devices.json` in the same directory, never
    // into it, so a settings write cannot damage the device catalogue.
    .manage(SettingsStore::new(paths::devices_dir()))
    // Shared by the background poll and by the manual refresh the frontend
    // fires on mount: one reconciliation gate, one tick lock, one set of
    // consecutive-miss counters.
    .manage(runtime::watcher::WatcherState::default())
    .manage(api::ApiState::new())
    // Saved places for the location section, for every device.
    .manage(widgets::geo::places::PlaceStore::new(paths::config_dir()))
    .manage(updater::UpdaterState::default())
    .setup(|app| {
      // The stores loaded before the logger existed.
      let warnings = [
        app
          .state::<ConfigStore>()
          .load_warning()
          .map(str::to_string),
        app.state::<DeviceStore>().load_warning(),
        compat::engine().warning(),
      ];
      for warning in warnings.into_iter().flatten() {
        log::error!("{warning}");
      }
      windows::main_window::keep_on_display(app.handle());
      // Before anything can launch a device: route events need the handle,
      // and an old per-device proxy has to be a route before the first start.
      egress::events::bind(app.handle().clone());
      {
        let known = app
          .state::<DeviceStore>()
          .list()
          .into_iter()
          .map(|device| device.id)
          .collect();
        egress::migrate_legacy(&known);
      }
      compat::engine().bind(std::sync::Arc::new(app.handle().clone()));
      api::apply_args_at_start(app.handle(), &std::env::args().collect::<Vec<_>>());
      api::start_if_enabled(app.handle());
      integrations::refresh_at_start(app.handle());
      windows::open_from_args(app.handle(), &std::env::args().collect::<Vec<_>>());
      // Bring `devices.json` back in line with the machine before the UI can
      // ask for the list: adopt anything still alive on its console port, and
      // release every record whose emulator died with the last session.
      let handle = app.handle().clone();
      tauri::async_runtime::spawn(async move {
        {
          let sdk_path = sdk::detect_sdk();
          let devices = handle.state::<DeviceStore>();
          let emulator = handle.state::<EmulatorStore>();
          let report =
            runtime::supervisor::reconcile(sdk_path.as_deref(), &devices, &emulator).await;
          if !report.is_empty() {
            log::info!("reconciled the fleet at launch: {report:?}");
            // A released or port-cleared record is inactive, so no later tick
            // will ever probe it. Tell the UI now or it keeps whatever the
            // first `list_devices` returned.
            runtime::watcher::emit_reconcile_report(&handle, &report);
          }
          // An adopted emulator still points at the gateway of the last
          // session, which is gone, so its traffic is blocked until it gets a
          // new one.
          egress::resume_adopted(
            report
              .adopted
              .iter()
              .filter_map(|id| devices.get(id))
              .collect(),
          );
        }
        // The status poll used to live in the frontend, where a hidden window
        // stopped it. It belongs here, and it starts only once reconciliation
        // has finished: a record left `booting` by a crashed session still
        // carries its old port, and the watcher's probe asks that port whether
        // it is up without asking *whose* it is. Started first, it could
        // promote a device to `running` against a stranger's emulator for a
        // tick. Reconciliation is what checks the AVD name on each live
        // console, so it goes first.
        //
        // Opening the gate is what holds the frontend's own mount-time
        // `refresh_device_status` back until here; the ordering is not the
        // watcher's alone to keep, because that command runs a full tick too.
        folder::resume(&handle);
        handle
          .state::<runtime::watcher::WatcherState>()
          .mark_reconciled();
        runtime::watcher::spawn(handle);
      });
      eco::watch::spawn(app.handle().clone());
      // Warm the host preflight off the UI thread. It spawns `emulator-check`
      // and `emulator -help-gpu`, and its answers are needed by the very first
      // `create_device` (for `hw.gpu.mode`) and every launch (for `-gpu`).
      // Without this the cost lands on whichever command asks first. The probe
      // deliberately does not cache a no-SDK result, so this is a cheap no-op
      // before the SDK is bootstrapped.
      // A crash skips the drop that removes an install's unpacked splits.
      tauri::async_runtime::spawn_blocking(apps::install::sweep_stale_staging);
      tauri::async_runtime::spawn_blocking(|| {
        let caps = hostcheck::host_capabilities();
        for warning in &caps.warnings {
          log::warn!("host preflight: {warning}");
        }
      });
      Ok(())
    })
    .on_window_event(|window, event| match event {
      // Closing the main window is a quit. With live devices or recordings
      // the close waits for the question in `lifecycle::quit`; without, the
      // fleet stops here, before the process goes away, and the device and
      // fleet windows close with it. Closing one of those closes only it.
      tauri::WindowEvent::CloseRequested { api, .. } if window.label() == windows::MAIN => {
        if lifecycle::quit::hold_close(window.app_handle()) {
          api.prevent_close();
        } else {
          lifecycle::quit::shut_down_now(window.app_handle());
          windows::close_others(window.app_handle());
        }
      }
      tauri::WindowEvent::Destroyed => windows::forget(window.label()),
      tauri::WindowEvent::Moved(_) | tauri::WindowEvent::Resized(_) => {
        windows::place::note(window.app_handle(), window.label());
      }
      _ => {}
    })
    .invoke_handler(tauri::generate_handler![
      // SDK: detection, bootstrap, images, licences.
      commands::detect_sdk_cmd,
      commands::sdk_status,
      commands::sdk_host_support_cmd,
      commands::sdk_host_support_offline_cmd,
      commands::bootstrap_sdk_cmd,
      commands::bootstrap_packages_cmd,
      commands::cancel_bootstrap_cmd,
      commands::list_available_images_cmd,
      commands::list_installed_images_cmd,
      commands::list_all_images_cmd,
      commands::list_images_detailed_cmd,
      commands::install_package_cmd,
      commands::cancel_install_cmd,
      commands::installs_in_flight_cmd,
      commands::image_dependents_cmd,
      commands::uninstall_system_image_cmd,
      commands::force_uninstall_system_image_cmd,
      commands::list_sdk_licenses_cmd,
      commands::accept_sdk_license_cmd,
      commands::revoke_sdk_license_cmd,
      commands::sdk_license_acceptances_cmd,
      // First-run setup: SDK, image and a default device in one call.
      commands::auto_setup_cmd,
      commands::setup_status_cmd,
      commands::setup_preview_cmd,
      commands::setup_licenses_cmd,
      // Downloads: pause, resume after a quit, cache, tools, local images.
      commands::pause_install_cmd,
      commands::clear_paused_download_cmd,
      commands::interrupted_installs_cmd,
      commands::download_cache_size_cmd,
      commands::clear_download_cache_cmd,
      commands::set_install_limit_cmd,
      commands::list_tools_cmd,
      commands::install_local_image_cmd,
      commands::missing_device_images_cmd,
      commands::host_limits_cmd,
      // Host preflight.
      commands::host_capabilities,
      commands::recommended_gpu_mode,
      commands::emulator_features,
      commands::abi_supported_on_host,
      commands::emulator_launch_flags,
      // Devices: catalog, lifecycle, status.
      commands::list_device_presets,
      commands::list_devices,
      commands::device_store_warning,
      commands::create_device,
      commands::delete_device,
      commands::start_device,
      commands::stop_device,
      commands::restart_device,
      commands::open_device_log,
      commands::set_device_audio,
      commands::check_device_alive,
      commands::refresh_device_status,
      commands::get_app_config,
      // AVD hardware and disk.
      commands::read_device_hardware,
      commands::update_device_hardware,
      commands::device_hardware_limits,
      commands::disk_info,
      commands::resize_disk,
      commands::finish_disk_resize,
      commands::rollback_disk_resize,
      // Fingerprint.
      commands::get_device_fingerprint,
      commands::build_spoof_module,
      commands::probe_fingerprint,
      commands::probe_fingerprint_apk,
      commands::verify_fingerprint_claims,
      commands::get_integrity_preview,
      commands::root_device,
      commands::check_device_rooted,
      commands::deploy_spoof,
      // adb service: devices, shell, packages, transfer, forwarding, root.
      commands::adb_devices,
      commands::adb_shell,
      commands::adb_install_apk,
      commands::adb_uninstall_package,
      commands::adb_list_packages,
      commands::adb_package_info,
      commands::adb_push,
      commands::adb_pull,
      commands::adb_forward_add,
      commands::adb_forward_remove,
      commands::adb_forward_list,
      commands::adb_root,
      commands::adb_unroot,
      commands::adb_remount,
      commands::adb_wait_for_device,
      // Emulator console.
      commands::console_send,
      commands::console_verbs,
      commands::console_ping,
      // Apps: APK install, package management, file transfer.
      commands::inspect_apk,
      commands::plan_install_sources,
      commands::install_apk,
      commands::install_apk_fleet,
      commands::list_packages,
      commands::read_app_labels,
      commands::package_details,
      commands::uninstall_package,
      commands::clear_package_data,
      commands::force_stop_package,
      commands::launch_package,
      commands::set_package_enabled,
      commands::set_package_permission,
      commands::push_file,
      commands::stop_file_transfer,
      commands::list_guest_folder,
      commands::pull_file,
      // Capture: screenshots and screen recording.
      commands::take_screenshot,
      commands::take_fleet_screenshot,
      commands::start_recording,
      commands::stop_recording,
      commands::capture_history,
      commands::read_capture,
      commands::recording_status,
      commands::capture_settings,
      // Per-device settings: locale, timezone, root, clipboard, properties.
      commands::get_device_settings,
      commands::device_settings_warning,
      commands::forget_device_settings,
      commands::set_locale,
      commands::get_app_locale,
      commands::set_timezone,
      commands::get_clipboard,
      commands::set_clipboard,
      commands::set_clipboard_sync,
      commands::root_status,
      commands::toggle_root,
      commands::remount_system,
      commands::set_writable_system,
      commands::list_properties,
      commands::set_property,
      commands::stored_device_settings,
      commands::save_boot_state,
      commands::clear_boot_state,
      // Fleet: cloning, fan-out instances, batch operations.
      commands::clone_preflight,
      commands::clone_device,
      commands::cancel_clone,
      commands::fan_out_preflight,
      commands::fan_out,
      commands::list_instances,
      commands::stop_instance,
      commands::stop_all_instances,
      commands::recover_avd_locks,
      commands::run_batch,
      commands::cancel_batch,
      commands::batches_in_flight,
      commands::fleet_devices_dir,
      // GPS and route playback.
      commands::set_location,
      commands::get_location,
      commands::build_nmea,
      commands::send_nmea,
      commands::load_route,
      commands::play_route,
      commands::pause_route,
      commands::stop_route,
      commands::route_status,
      commands::set_route_speed,
      commands::set_route_looping,
      commands::clear_route,
      commands::seek_route,
      commands::route_preview,
      commands::list_places,
      commands::save_place,
      commands::delete_place,
      // Logs: logcat, bug reports, crash capture.
      commands::start_logcat,
      commands::stop_logcat,
      commands::logcat_status,
      commands::set_logcat_filter,
      commands::export_logcat,
      commands::capture_bugreport,
      commands::cancel_bugreport,
      commands::suggest_bugreport_filename,
      commands::list_crashes,
      // Networking: port mappings, proxy, DNS, packet capture.
      commands::list_redirects,
      commands::add_redirect,
      commands::remove_redirect,
      commands::list_forwards,
      commands::add_forward,
      commands::remove_forward,
      commands::add_reverse,
      commands::remove_reverse,
      commands::set_dns,
      commands::capture_status,
      commands::start_packet_capture,
      commands::stop_packet_capture,
      commands::default_capture_file,
      commands::launch_settings,
      commands::reset_network_settings,
      commands::wifi_support,
      // Routes: proxies, VPNs, and the local gateway of each device.
      commands::egress_library,
      commands::egress_save_proxy,
      commands::egress_update,
      commands::egress_delete,
      commands::egress_import_preview,
      commands::egress_import_commit,
      commands::egress_export,
      commands::egress_export_file,
      commands::egress_read_import_file,
      commands::egress_check,
      commands::egress_check_history,
      commands::egress_assign,
      commands::egress_device_route,
      commands::egress_core_status,
      commands::egress_core_install,
      // Sensors, rotation, folding, fingerprint reader.
      commands::list_sensors,
      commands::get_sensor,
      commands::set_sensor,
      commands::get_rotation,
      commands::rotate_device,
      commands::follow_screen,
      commands::set_orientation,
      commands::enable_auto_rotate,
      commands::get_posture,
      commands::set_posture,
      commands::fold_device,
      commands::unfold_device,
      commands::touch_finger,
      commands::remove_finger,
      // Snapshots and boot policy.
      commands::list_snapshots,
      commands::snapshot_availability,
      commands::save_snapshot,
      commands::load_snapshot,
      commands::delete_snapshot,
      commands::current_snapshot,
      commands::set_quickboot_autosave,
      commands::get_boot_policy,
      commands::set_boot_policy,
      commands::check_snapshot_loadable,
      commands::wipe_device,
      commands::export_snapshot,
      commands::inspect_snapshot_archive,
      commands::import_snapshot,
      commands::cancel_snapshot_archive,
      // Device state: battery, link shaping, cellular.
      commands::get_battery,
      commands::set_battery,
      commands::get_network_state,
      commands::set_network_profile,
      commands::list_network_profiles,
      commands::get_cellular_state,
      commands::set_cellular_state,
      commands::set_signal,
      commands::send_sms,
      commands::place_call,
      commands::end_call,
      commands::respond_to_call,
      commands::set_phone_number,
      // Live device tiles and input injection.
      commands::start_device_stream,
      commands::stop_device_stream,
      commands::set_stream_rate,
      commands::stop_all_device_streams,
      commands::list_device_streams,
      // A device, or the fleet wall, in its own window.
      commands::open_device_window,
      commands::open_fleet_window,
      commands::device_window_target,
      commands::fit_device_window,
      commands::drag_device_window_edge,
      commands::device_screen_corners,
      commands::show_device_controls,
      commands::send_touch,
      commands::send_swipe,
      commands::send_key,
      commands::send_text,
      commands::send_pointer,
      commands::list_keymaps,
      commands::save_keymap,
      commands::delete_keymap,
      commands::set_keymap_settings,
      commands::export_keymap,
      commands::import_keymap,
      commands::keymap_foreground,
      commands::send_scroll,
      // Macros.
      commands::macro_state,
      commands::list_macros,
      commands::save_macro,
      commands::delete_macro,
      commands::export_macro,
      commands::import_macro,
      commands::start_macro_recording,
      commands::stop_macro_recording,
      commands::cancel_macro_recording,
      commands::play_macro,
      commands::stop_macro,
      commands::device_poster,
      // Device menu.
      commands::rename_device,
      commands::create_sync_group,
      commands::update_sync_group,
      commands::delete_sync_group,
      commands::list_sync_groups,
      commands::set_sync_enabled,
      // Local API and MCP server.
      commands::api_status,
      commands::api_set_enabled,
      commands::api_set_port,
      commands::api_set_bridge_options,
      commands::api_reveal_token,
      commands::api_rotate_token,
      commands::api_recent_requests,
      // AI client install and API examples.
      commands::integrations_list,
      commands::integrations_add,
      commands::integrations_add_all,
      commands::integrations_update,
      commands::integrations_remove,
      commands::integrations_remove_all,
      commands::integrations_preview,
      commands::integrations_try,
      commands::integrations_save_openapi,
      // In-app updates.
      commands::updater_check,
      commands::updater_download,
      commands::updater_restart,
      commands::updater_open_release,
      // Pause, eco mode and the device extras.
      commands::pause_device,
      commands::resume_device,
      commands::paused_devices,
      commands::eco_settings,
      commands::set_eco_mode,
      commands::set_device_fps_limit,
      commands::eco_levels,
      commands::device_window_prefs,
      commands::set_device_window_prefs,
      commands::sync_device_window_prefs,
      commands::shake_device,
      commands::open_device_link,
      commands::device_cameras,
      commands::set_device_cameras,
      commands::list_webcams,
      commands::plan_media_import,
      commands::import_media,
      // The folder of an emulator.
      commands::dropped_folder,
      commands::device_folder,
      commands::set_device_folder,
      commands::confirm_device_folder,
      // Android apps without an emulator.
      commands::compat_status,
      commands::compat_licence,
      commands::compat_setup,
      commands::compat_cancel_setup,
      commands::compat_apps,
      commands::compat_plan,
      commands::compat_add,
      commands::compat_open,
      commands::compat_close,
      commands::compat_remove,
      commands::compat_duplicate,
      commands::compat_rename,
      commands::compat_set_options,
      commands::compat_screenshot,
    ])
    .build(windows::main_window::starts_dark(
      tauri::generate_context!(),
    ))
    .expect("error while building tauri application");

  app.run(|handle, event| match event {
    tauri::RunEvent::ExitRequested { api, .. } => {
      if lifecycle::quit::hold_exit(handle) {
        api.prevent_exit();
      } else {
        lifecycle::quit::shut_down_now(handle);
      }
    }
    tauri::RunEvent::Exit => lifecycle::quit::shut_down_now(handle),
    #[cfg(target_os = "macos")]
    tauri::RunEvent::Reopen { .. } => lifecycle::quit::show_window(handle),
    _ => {}
  });
}
