//! One folder of this computer for each emulator, the same on both sides.
//!
//! In Android it is [`guest::ROOT`], so it shows as "Computer" in the Files
//! app, and the gallery and the players find what is in it. While the emulator
//! runs, a [`worker`] sleeps until one side changes ([`watch`]), reads both
//! sides, asks [`plan`] what to do with the help of the last common state
//! ([`record`]), and does it ([`steps`]).
//!
//! # What must never happen
//!
//! - A file is lost. Deleted in Android means the trash here. When both sides
//!   changed a file, both versions stay. The rules are in [`plan`].
//! - A folder that cannot be read counts as deleted. A folder that is gone, or
//!   suddenly empty, stops the work. A folder that is not the one from before
//!   ([`host::identity`]) deletes nothing.
//! - Android goes back in time, with a snapshot or a wipe, and its missing
//!   files count as deleted. Android holds a mark of the last common state, and
//!   the record holds the same mark. When they differ, nothing is deleted.
//! - The emulator hangs. It cannot save its state while a file connection is
//!   open, so the worker closes all of them first ([`hold_still`], [`end`]).
//! - Half a file is seen. On both sides a file has a hidden name until it is
//!   whole, and a rename gives it its own.

mod guest;
mod host;
mod link;
mod manager;
mod names;
mod plan;
mod record;
mod state;
mod steps;
mod tree;
mod watch;
mod wire;
mod worker;

use link::Link;
pub use manager::{
  changed, confirm, device_ready, end, forget, get, hold_still, resume, set, stop_all,
};
pub use state::DeviceFolder;
