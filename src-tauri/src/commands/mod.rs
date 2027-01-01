//! Tauri command surface, split by area.
//!
//! Every `#[tauri::command]` lives in exactly one area module. The glob
//! re-exports below keep `commands::<fn>` resolvable for `generate_handler!`
//! in `lib.rs`.
//!
//! A new command goes into the area module it belongs to, or into a new
//! `commands/<area>.rs` declared here. Nothing but `pub mod` lines and these
//! re-exports belongs in this file, so parallel work never collides in it.

pub mod api;
pub mod compat;
pub mod egress;
pub mod integrations;
pub mod phones;
pub mod places;
pub mod storage;
pub mod updater;

pub use api::*;
pub use compat::*;
pub use egress::*;
pub use integrations::*;
pub use phones::*;
pub use places::*;
pub use storage::*;
pub use updater::*;
