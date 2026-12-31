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
//! - A snapshot holds half of a copy. The worker closes its connections before
//!   the emulator saves or loads its state ([`hold_still`], [`end`]).
//! - The last copy goes. What the user deletes on the computer is put away in
//!   Android for some weeks ([`guest::put_away`]). A copy in Android is removed
//!   at once only while its original is here. And the record calls a file known
//!   only when both sides have it on their disk, so an emulator that is killed
//!   or a power cut never looks like a deletion ([`flush`]).
//! - Half a file is seen. On both sides a file has a hidden name until it is
//!   whole, and a rename gives it its own.

mod allowed;
mod flush;
mod guest;
mod host;
mod link;
mod manager;
mod names;
mod plan;
mod record;
mod renames;
mod state;
mod steps;
mod tree;
mod watch;
mod wire;
mod worker;

pub use allowed::check;
use link::Link;
pub use manager::{
  changed, confirm, device_ready, end, forget, get, hold_still, resume, set, stop_all,
};
pub use state::{Answer, DeviceFolder};
