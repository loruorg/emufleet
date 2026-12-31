//! Tauri command surface, split by area.
//!
//! Every `#[tauri::command]` lives in exactly one area module. The glob
//! re-exports below keep `commands::<fn>` resolvable, so `lib.rs`'s
//! `generate_handler!` paths (and the generated `__cmd__*` /
//! `__tauri_command_name_*` helper macros beside each command) stay unchanged
//! when a command moves between area modules.
//!
//! A new command goes into the area module it belongs to, or into a new
//! `commands/<area>.rs` declared here. Nothing but `pub mod` lines and these
//! re-exports belongs in this file, so parallel work never collides in it.

pub mod adb;
pub mod api;
pub mod apps;
pub mod avd;
pub mod capture;
pub mod compat;
pub mod console;
pub mod device;
pub mod devsettings;
pub mod eco;
pub mod egress;
pub mod extras;
pub mod fingerprint;
pub mod fleet;
pub mod folder;
pub mod geo;
pub mod host;
pub mod integrations;
pub mod keymap;
pub mod limits;
pub mod logs;
pub mod macros;
pub mod nettools;
pub mod places;
pub mod poster;
pub mod rename;
pub mod sdk;
pub mod sensors;
pub mod setup;
pub mod snapshot;
pub mod snapshot_archive;
pub mod state;
pub mod stream;
pub mod updater;
pub mod vmstate;
pub mod window;
pub mod window_prefs;

pub use adb::*;
pub use api::*;
pub use apps::*;
pub use avd::*;
pub use capture::*;
pub use compat::*;
pub use console::*;
pub use device::*;
pub use devsettings::*;
pub use eco::*;
pub use egress::*;
pub use extras::*;
pub use fingerprint::*;
pub use fleet::*;
pub use folder::*;
pub use geo::*;
pub use host::*;
pub use integrations::*;
pub use keymap::*;
pub use limits::*;
pub use logs::*;
pub use macros::*;
pub use nettools::*;
pub use places::*;
pub use poster::*;
pub use rename::*;
pub use sdk::*;
pub use sensors::*;
pub use setup::*;
pub use snapshot::*;
pub use snapshot_archive::*;
pub use state::*;
pub use stream::*;
pub use updater::*;
pub use vmstate::*;
pub use window::*;
pub use window_prefs::*;
