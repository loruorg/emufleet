//! Host preflight commands.
//!
//! [`crate::hostcheck`] caches its probe for the session, so the
//! `emulator-check` and `emulator -help-gpu` subprocesses run at most once
//! each. **Cached is not the same as cheap**, and these were all plain
//! `pub fn`, which compiles to `ExecutionContext::Blocking` and runs the body
//! inline on the thread that dispatches IPC:
//!
//! - On a cache miss the body takes the process-wide `PROBE_LOCK` and spawns
//!   `emulator-check` with five subcommands and `emulator -help-gpu`, each
//!   bounded by a ten-second deadline. `lib.rs` warms that probe from a
//!   `spawn_blocking` task at setup, but nothing orders the frontend's first
//!   invoke after it, so a call arriving mid-probe blocked the UI thread on
//!   the mutex until the warm-up finished. Measured against the SDK on this
//!   machine that is about 60 ms (`emulator-check accel hyper-v cpu-info
//!   window-mgr desktop-env` 0.034 s, `emulator -help-gpu` 0.025 s) — a hitch
//!   rather than a freeze, but up to 20 s when both probes hit their deadlines,
//!   which is exactly what those deadlines exist for.
//! - [`host_capabilities`] deliberately does not cache a no-SDK answer, so
//!   without an SDK every call re-runs `detect_sdk` and its filesystem stats.
//! - [`emulator_features`] does not touch `PROBE_LOCK` at all — it has its own
//!   `OnceLock` — but it still reads `advancedFeatures.ini` off disk.
//!
//! So every command here is an `async fn` and everything that can block goes to
//! a blocking worker. [`abi_supported_on_host`] is genuinely pure and needs no
//! hop; it is `async` because a synchronous `#[tauri::command]` in this crate
//! is always a mistake waiting to be copied.

use crate::hostcheck::{self, AbiVerdict, HostCapabilities, features::EmulatorFeatures};

/// Run a probe on the blocking pool.
///
/// None of these commands returns a `Result`, so the worker's own failure has
/// to produce an answer rather than an error. `spawn_blocking` only fails when
/// the runtime is going away, and the probe is `Copy` — every one of them is a
/// plain function or a closure over a `Copy` value — so the fallback is simply
/// to run it here. By then the cache usually makes that a map lookup.
async fn blocking<T, F>(work: F) -> T
where
  F: FnOnce() -> T + Copy + Send + 'static,
  T: Send + 'static,
{
  tauri::async_runtime::spawn_blocking(work)
    .await
    .unwrap_or_else(|_| work())
}

/// The full host preflight: acceleration verdict, GPU recommendation, CPU and
/// desktop information, and the warnings a user needs to see before blaming
/// the app for a slow device.
#[tauri::command]
pub async fn host_capabilities() -> HostCapabilities {
  blocking(hostcheck::host_capabilities).await
}

/// Just the renderer decision, for callers that only need the `-gpu` value.
#[tauri::command]
pub async fn recommended_gpu_mode() -> hostcheck::gpu::GpuRecommendation {
  blocking(|| hostcheck::host_capabilities().gpu).await
}

/// The emulator's shipped `advancedFeatures.ini`, read at runtime. No value in
/// here is a compiled-in default; see the module docs for why that matters.
#[tauri::command]
pub async fn emulator_features() -> EmulatorFeatures {
  blocking(hostcheck::emulator_features).await
}

/// Whether an ABI can run on this host. Exposed so the create-device form can
/// grey out or explain an image that would never boot, instead of letting the
/// user build a dead AVD.
///
/// The one command here that spawns nothing and reads nothing: it is a table
/// lookup against the host's own architecture.
#[tauri::command]
pub async fn abi_supported_on_host(abi: String) -> AbiVerdict {
  hostcheck::abi_supported_on_host(&abi)
}

/// The `-gpu`/`-accel` arguments this host should launch with.
#[tauri::command]
pub async fn emulator_launch_flags(headless: bool) -> Vec<String> {
  blocking(move || hostcheck::launch_flags(headless)).await
}

#[cfg(test)]
mod tests {
  use super::*;

  /// A `#[tauri::command] pub fn` runs inline on the thread that dispatches
  /// IPC. Four of these five take the process-wide probe lock or read a file,
  /// so as plain `pub fn`s a call landing while the startup warm-up was still
  /// probing blocked the UI thread on that mutex. Only an `async fn` satisfies
  /// this bound; making any of them synchronous again stops the crate
  /// compiling.
  #[test]
  fn every_host_command_is_async() {
    fn assert_async_0<F: std::future::Future>(_: fn() -> F) {}
    fn assert_async_1<A, F: std::future::Future>(_: fn(A) -> F) {}

    assert_async_0(host_capabilities);
    assert_async_0(recommended_gpu_mode);
    assert_async_0(emulator_features);
    assert_async_1(abi_supported_on_host);
    assert_async_1(emulator_launch_flags);
  }

  /// Being `async` is only half of it: an `async fn` that probes inline stalls
  /// a runtime worker instead of the IPC thread. Everything that can take
  /// `PROBE_LOCK` or touch the filesystem has to go to a blocking worker.
  #[test]
  fn every_probing_command_hands_its_body_to_a_blocking_worker() {
    let source = include_str!("host.rs");
    for name in [
      "pub async fn host_capabilities(",
      "pub async fn recommended_gpu_mode(",
      "pub async fn emulator_features(",
      "pub async fn emulator_launch_flags(",
    ] {
      let body = source
        .split_once(name)
        .unwrap_or_else(|| panic!("{name} is still declared here"))
        .1
        .split_once("\n}\n")
        .expect("the command has a body")
        .0;
      assert!(
        body.contains("blocking("),
        "{name} must run its probe on a blocking worker"
      );
    }
  }

  /// The commands still answer, and with the shape the frontend expects.
  #[tokio::test]
  async fn a_preflight_answer_is_still_shaped_like_one() {
    let verdict = abi_supported_on_host("arm64-v8a".to_string()).await;
    assert!(!verdict.abi.is_empty());
    assert!(!emulator_launch_flags(true).await.is_empty());
  }
}
