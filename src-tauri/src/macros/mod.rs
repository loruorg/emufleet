//! Macros: record the input a device gets, edit it as steps, and play it
//! back on one device or many.
//!
//! - [`model`]: a macro, its steps and how it plays.
//! - [`store`]: the library, `macros.json` in the data folder.
//! - [`record`]: the recorder, fed by [`crate::stream::input::Injector`].
//! - [`engine`]: the timing of one device's playback.
//! - [`runs`]: playback on many devices, each on its own clock.
//! - [`device`]: the real target and the events the windows hear.

pub mod device;
pub mod engine;
pub mod model;
pub mod record;
pub mod runs;
pub mod store;
