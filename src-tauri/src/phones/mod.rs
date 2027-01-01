//! Phones: profiles that apps run on. Everything that an app can read from a
//! device comes from its phone.
//!
//! - [`catalog`]: the models, with facts that their makers published.
//! - [`countries`]: languages, time zones, places and operators.
//! - [`made`]: identifiers and the state of a phone, from a random seed.
//! - [`derive`]: values that follow from others, and values that must fit.
//! - [`values`]: one JSON object with all values, its checks and its paths.
//! - [`movement`]: a place that follows a track.
//! - [`store`]: which phones there are, in one file.
//! - [`model`]: what crosses IPC, field for field `src/types/phones.ts`.
//!
//! [`crate::compat`] runs the apps and hands a phone over to them.

pub mod catalog;
pub mod countries;
pub mod derive;
pub mod made;
pub mod model;
pub mod movement;
pub mod rng;
pub mod store;
pub mod values;

#[cfg(test)]
mod tests;

pub use store::Phones;
