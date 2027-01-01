//! Android apps that run as programs of this computer.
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
//! - [`engine`]: ties these together. [`add`], [`run`], [`work`] and
//!   [`setup`] hold its longer parts.
//! - [`abi`]: which libraries an app needs that are not there.
//! - [`adb`]: the address of an app for adb and Appium.
//! - [`browser`]: an app that shows web pages.
//! - [`phone`]: the phone of an app, and its changes while the app is open.
//!   [`walk`]: a phone that moves. [`route`]: its way to the internet.
//! - [`prepare`]: makes the first start of an app fast.
//! - [`host`]: the windows.
//! - [`label`]: the name of an app, from its APK.
//! - [`licence`]: Google's license for the Android files.
//! - [`picture`]: pictures of apps. [`shared`]: the folder of an app.

pub mod abi;
pub mod adb;
pub mod add;
pub mod apk;
pub mod browser;
pub mod calls;
pub mod driver;
pub mod engine;
pub mod files;
pub mod host;
mod label;
pub mod library;
mod licence;
pub mod live;
pub mod model;
pub mod phone;
pub mod picture;
pub mod prepare;
pub mod program;
pub mod route;
pub mod run;
pub mod setup;
mod shared;
mod walk;
pub mod work;

#[cfg(all(test, target_os = "linux"))]
mod real;
#[cfg(test)]
mod tests;

pub use engine::{engine, has_files};
