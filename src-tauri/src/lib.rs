mod api;
mod cli;
mod commands;
mod compat;
mod config;
mod disk;
mod download;
mod eggs;
mod egress;
mod geo;
mod integrations;
mod main_window;
mod old_emulators;
mod paths;
mod phones;
mod proc;
mod quit;
mod store;
mod tunnel;
mod updater;

use crate::config::ConfigStore;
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
  let builder = tauri::Builder::default()
    .plugin(
      // Info, and a file large enough to keep a failed start.
      tauri_plugin_log::Builder::new()
        .level(log::LevelFilter::Info)
        .max_file_size(LOG_FILE_BYTES)
        .rotation_strategy(tauri_plugin_log::RotationStrategy::KeepSome(LOG_FILES_KEPT))
        .build(),
    )
    // A second start does what its command line asks, or brings the window of
    // the running app to the front.
    .plugin(tauri_plugin_single_instance::init(|app, argv, _cwd| {
      if !api::apply_args(app, &argv) {
        main_window::show(app);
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
    .manage(ConfigStore::load())
    .manage(api::ApiState::new())
    .manage(geo::places::PlaceStore::new(paths::config_dir()))
    .manage(updater::UpdaterState::default())
    .setup(|app| {
      // The stores loaded before the logger existed.
      let config = app.state::<ConfigStore>();
      let config = config.load_warning().map(str::to_string);
      for warning in config.into_iter().chain(compat::engine().warnings()) {
        log::error!("{warning}");
      }
      main_window::keep_on_display(app.handle());
      #[cfg(windows)]
      main_window::show_icon(app.handle());
      egress::events::bind(app.handle().clone());
      compat::engine().bind(std::sync::Arc::new(app.handle().clone()));
      api::apply_args_at_start(app.handle(), &std::env::args().collect::<Vec<_>>());
      api::start_if_enabled(app.handle());
      integrations::refresh_at_start(app.handle());
      // A kill skips the drop that removes a folder for a moment.
      tauri::async_runtime::spawn_blocking(disk::staging::sweep_stale_staging);
      // Emulators ran on without EmuFleet 0.3, and nobody else can end them.
      tauri::async_runtime::spawn_blocking(|| {
        old_emulators::Leftovers::of_this_computer().stop();
      });
      Ok(())
    })
    .on_window_event(|window, event| {
      // Closing the window is a quit. With open apps it waits for the
      // question in `quit`.
      if let tauri::WindowEvent::CloseRequested { api, .. } = event {
        if quit::hold(window.app_handle()) {
          api.prevent_close();
        } else {
          quit::shut_down_now(window.app_handle());
        }
      }
    })
    .invoke_handler(tauri::generate_handler![
      // Android apps.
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
      // The phones that they run on.
      commands::phones,
      commands::phone_models,
      commands::phone_countries,
      commands::phone_create,
      commands::phone_rename,
      commands::phone_change,
      commands::phone_reset,
      commands::phone_set_country,
      commands::phone_new_identifiers,
      commands::phone_duplicate,
      commands::phone_remove,
      commands::phone_set_route,
      commands::phone_follow_route,
      commands::phone_move,
      commands::phone_movement,
      commands::phone_track,
      // Saved places.
      commands::list_places,
      commands::save_place,
      commands::delete_place,
      // Routes: proxies, VPNs, and the local gateway of each app.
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
      commands::egress_core_status,
      commands::egress_core_install,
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
      // Files and folders of this computer.
      commands::data_folder,
      commands::dropped_folder,
      commands::old_emulators,
      commands::delete_old_emulators,
    ])
    .build(main_window::starts_dark(tauri::generate_context!()))
    .expect("error while building tauri application");

  app.run(|handle, event| match event {
    tauri::RunEvent::ExitRequested { api, .. } => {
      if quit::hold(handle) {
        api.prevent_exit();
      } else {
        quit::shut_down_now(handle);
      }
    }
    tauri::RunEvent::Exit => quit::shut_down_now(handle),
    #[cfg(target_os = "macos")]
    tauri::RunEvent::Reopen { .. } => main_window::show(handle),
    _ => {}
  });
}
