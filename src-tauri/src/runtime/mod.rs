//! The emulator runtime: who owns which port, which processes are alive, and
//! what a probe result means for a device's recorded status.
//!
//! The four modules split along the lines the bugs did.
//!
//! - [`proc`] is the only place a child process is created. It hides the
//!   Windows console window and puts a deadline on every wait.
//! - [`port_pool`] owns console/adb port allocation, with a real probe and a
//!   real release, replacing a counter that walked out of adb's scan range.
//! - [`supervisor`] holds the launch-time reconciliation, the exit-time
//!   cleanup, and the pure status machine both of those and the watcher share.
//! - [`watcher`] runs the poll that used to live in the frontend and pushes a
//!   full boot report to the UI instead of a boolean.
//! - [`adb_server`] is EmuFleet's own adb server on a private port.
//! - [`output`] keeps the emulator's stdout and stderr in one log per device.
//! - [`teardown`] is the single definition of "stop everything this device
//!   owns". Eleven subsystems attach something long-lived to a running device;
//!   every lifecycle point calls one of its two functions rather than calling
//!   eleven subsystems itself.

pub mod adb_server;
pub mod output;
pub mod port_pool;
pub mod proc;
pub mod supervisor;
pub mod teardown;
pub mod watcher;
