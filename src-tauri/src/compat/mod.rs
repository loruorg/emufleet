//! Android apps that run as programs of this computer, without an emulator.
//!
//! BareAPK (<https://github.com/loruorg/bareapk>) runs the apps. EmuFleet
//! keeps the library, starts one `bareapk driver` for all apps, and shows
//! what each one does.
//!
//! - [`model`]: what crosses IPC, field for field `src/types/compat.ts`.
//! - [`library`]: which apps there are, in one file.
//! - [`files`]: the folders of the apps, and the only place that deletes one.
//! - [`apk`]: what an APK is, read without BareAPK.
//! - [`program`]: where the `bareapk` program is, and how it gets here.
//! - [`driver`]: the process and its JSON lines. [`calls`]: what they mean.
//! - [`live`]: which apps are starting, running or closing.
//! - [`engine`]: ties these together. [`add`], [`run`] and [`setup`] hold
//!   its longer parts.
//! - [`route`]: an app behind a proxy or VPN.
//! - [`prepare`]: makes the first start of an app fast.
//! - [`host`]: the windows and the emulators.

pub mod add;
pub mod apk;
pub mod calls;
pub mod driver;
pub mod engine;
pub mod files;
pub mod host;
pub mod library;
pub mod live;
pub mod model;
pub mod prepare;
pub mod program;
pub mod route;
pub mod run;
pub mod setup;

#[cfg(all(test, target_os = "linux"))]
mod real;
#[cfg(test)]
mod tests;

pub use engine::engine;
