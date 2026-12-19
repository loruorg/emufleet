//! Coherent, deterministic Android device profiles and their verified coverage.
//! Unsupported runtime-hook and image surfaces remain explicit non-claims.

pub mod android_version;
pub mod coverage;
pub mod deploy;
pub mod emulator_tells;
pub mod hardware;
pub mod identifiers;
pub mod integrity;
pub mod magisk;
pub mod probe;
pub mod profile;
pub mod props;
pub mod rng;
pub mod root;

pub use profile::generate;
