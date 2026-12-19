//! Post-creation AVD editing: virtual hardware and the data partition.
//!
//! `avd_manager` creates an AVD once, from a `DevicePreset`. Everything here
//! changes one that already exists, which is a different problem with
//! different rules:
//!
//! - [`ini`] patches `config.ini` in place. The file is shared with the
//!   emulator and Android Studio, so an edit must preserve every key, comment
//!   and line ending it does not own.
//! - [`limits`] mirrors the emulator's own silent clamps, so the value a user
//!   sets is the value they get.
//! - [`tools`] resolves the `qemu-img` and e2fsprogs binaries the emulator
//!   package already ships, in AOSP's own search order.
//! - [`edit`] applies a hardware change and refuses to run while the AVD is
//!   open.
//! - [`disk`] grows `/data`, either keeping the data (grow the qcow2 pair,
//!   then `resize2fs` online in the guest) or by wiping it (mandatory on Play
//!   Store images, where `adb root` is refused).
//!
//! Nothing in this module depends on the rest of the crate, so all of it is
//! unit-testable without an emulator, an SDK, or a Tauri runtime. The glue to
//! `DeviceStore`, `paths` and `sdk` lives in `commands::avd`.

pub mod disk;
pub mod edit;
pub mod ini;
pub mod limits;
pub mod tools;
