//! On-disk persistence primitives.
//!
//! Everything EmuFleet keeps between runs is a small JSON document, and every
//! one of them is the sole record of something expensive on disk. They are
//! written through [`atomic_json`] so a crash cannot leave a half-file, and
//! read through it so an unreadable file is preserved rather than silently
//! replaced with an empty one.

pub mod atomic_json;
