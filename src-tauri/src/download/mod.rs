//! Files from the internet: one HTTP client, downloads that go on where they
//! stopped, and the check of what arrived.

pub mod cancel;
pub mod checksum;
pub mod http;
pub mod throttle;
pub mod transfer;

pub use cancel::CancellationToken;
