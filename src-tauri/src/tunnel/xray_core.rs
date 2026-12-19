//! The pinned Xray core: which release, where it lives under the data folder,
//! and how it is downloaded and checked. It is downloaded only when the user
//! asks for it, never bundled.

use crate::egress::upstream::{DialError, DialErrorKind};
use crate::runtime::proc::{capture_async, hidden_command};
use futures_util::StreamExt;
use sha2::{Digest, Sha256};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::time::Duration;
use tokio::io::AsyncWriteExt;

/// The pinned release of github.com/XTLS/Xray-core.
pub const VERSION: &str = "26.10.21";
const RELEASE_URL: &str = "https://github.com/XTLS/Xray-core/releases/download";
/// Each release archive is about 15 MB.
const MAX_DOWNLOAD_BYTES: u64 = 128 * 1024 * 1024;
const PROGRESS_STEP: u64 = 256 * 1024;
const VERSION_TIMEOUT: Duration = Duration::from_secs(15);
/// Files taken from the archive. Everything else stays in it.
const DATA_FILES: [&str; 2] = ["geoip.dat", "geosite.dat"];

struct Asset {
  os: &'static str,
  arch: &'static str,
  file: &'static str,
  /// From the release's `.dgst` file, checked against a download.
  sha256: &'static str,
}

const ASSETS: [Asset; 6] = [
  Asset {
    os: "macos",
    arch: "aarch64",
    file: "Xray-macos-arm64-v8a.zip",
    sha256: "926cc55fda2a8757dabe4f22dc98772f218ace025f101bd0b68aee232e59d5dc",
  },
  Asset {
    os: "macos",
    arch: "x86_64",
    file: "Xray-macos-64.zip",
    sha256: "8e5169b429e76ce5f550c8294db465bc259f30c158ba900aa40802b76ad2f66e",
  },
  Asset {
    os: "linux",
    arch: "x86_64",
    file: "Xray-linux-64.zip",
    sha256: "0eec3ed4163c273d8c8bf821f7d219e257921cf584aa3fb970715e458e631978",
  },
  Asset {
    os: "linux",
    arch: "aarch64",
    file: "Xray-linux-arm64-v8a.zip",
    sha256: "d1304946c486d98e6b886e9b931eaaaebb23835b30e217638037b7f2721d4e9c",
  },
  Asset {
    os: "windows",
    arch: "x86_64",
    file: "Xray-windows-64.zip",
    sha256: "fc58c39ee2f2717b4c54d28d374362389e5319b20ae44aea76ea45a5243ec827",
  },
  Asset {
    os: "windows",
    arch: "aarch64",
    file: "Xray-windows-arm64-v8a.zip",
    sha256: "bb44af3380c9975f951ce7645c04d56ab600040e68f23974a2806e08e0a3f872",
  },
];

fn asset_for(os: &str, arch: &str) -> Option<&'static Asset> {
  ASSETS.iter().find(|a| a.os == os && a.arch == arch)
}

fn exe_name() -> &'static str {
  if cfg!(windows) { "xray.exe" } else { "xray" }
}

fn cores_dir(data_root: &Path) -> PathBuf {
  data_root.join("cores").join("xray")
}

/// The installed core and its executable: the pinned version when present,
/// otherwise the newest one an earlier release of the app installed.
pub fn installed(data_root: &Path) -> Option<(String, PathBuf)> {
  let root = cores_dir(data_root);
  let pinned = root.join(VERSION).join(exe_name());
  if pinned.is_file() {
    return Some((VERSION.to_string(), pinned));
  }
  std::fs::read_dir(&root)
    .ok()?
    .filter_map(|entry| {
      let name = entry.ok()?.file_name().into_string().ok()?;
      let order = version_order(&name)?;
      let exe = root.join(&name).join(exe_name());
      exe.is_file().then_some((order, name, exe))
    })
    .max_by(|a, b| a.0.cmp(&b.0))
    .map(|(_, name, exe)| (name, exe))
}

/// `26.10.21` as numbers, so versions sort. `None` for anything else, such as
/// a staging folder.
fn version_order(name: &str) -> Option<Vec<u64>> {
  name.split('.').map(|part| part.parse().ok()).collect()
}

/// Download, verify and install the pinned core. Returns its version.
pub async fn install(
  data_root: &Path,
  progress: impl Fn(u64, Option<u64>) + Send + Sync,
) -> Result<String, DialError> {
  let asset = asset_for(std::env::consts::OS, std::env::consts::ARCH).ok_or_else(|| {
    DialError::new(
      DialErrorKind::Unsupported,
      "The Xray core has no build for this computer.",
    )
  })?;
  let root = cores_dir(data_root);
  let target = root.join(VERSION);
  if target.join(exe_name()).is_file() {
    return Ok(VERSION.to_string());
  }
  tokio::fs::create_dir_all(&root).await.map_err(storage)?;
  remove_staging(&root).await;
  let staging = root.join(format!(
    ".staging-{}",
    random_hex(8).unwrap_or_else(|| "0".repeat(16))
  ));
  tokio::fs::create_dir(&staging).await.map_err(storage)?;

  let result = async {
    let unpacked = unpack(&staging, asset, &progress).await?;
    match tokio::fs::rename(&unpacked, &target).await {
      Ok(()) => Ok(()),
      // Another install finished first.
      Err(_) if target.join(exe_name()).is_file() => Ok(()),
      Err(e) => Err(storage(e)),
    }
  }
  .await;
  let _ = tokio::fs::remove_dir_all(&staging).await;
  result?;
  remove_other_versions(&root).await;
  Ok(VERSION.to_string())
}

/// Download into `staging`, check the hash, extract, and run the core once.
/// Returns the folder that holds the finished core.
async fn unpack(
  staging: &Path,
  asset: &Asset,
  progress: &(impl Fn(u64, Option<u64>) + Send + Sync),
) -> Result<PathBuf, DialError> {
  let archive = staging.join(asset.file);
  let url = format!("{RELEASE_URL}/v{VERSION}/{}", asset.file);
  let digest = download(&url, &archive, progress).await?;
  if digest != asset.sha256 {
    return Err(DialError::new(
      DialErrorKind::Protocol,
      "The downloaded Xray core does not match its pinned checksum. Nothing was installed.",
    ));
  }
  let unpacked = staging.join(VERSION);
  let (from, to) = (archive.clone(), unpacked.clone());
  tokio::task::spawn_blocking(move || extract(&from, &to))
    .await
    .map_err(|_| broken_archive())??;
  check_runs(&unpacked.join(exe_name())).await?;
  Ok(unpacked)
}

/// Stream `url` to `path`. Returns the SHA-256 of what arrived, in hex.
async fn download(
  url: &str,
  path: &Path,
  progress: &(impl Fn(u64, Option<u64>) + Send + Sync),
) -> Result<String, DialError> {
  let failed = |e: &dyn std::fmt::Display| {
    DialError::new(
      DialErrorKind::Unreachable,
      format!("The Xray core download failed: {e}."),
    )
  };
  let client = crate::sdk::repository::http_client().map_err(|e| failed(&e))?;
  let response = client.get(url).send().await.map_err(|e| failed(&e))?;
  let status = response.status();
  if !status.is_success() {
    return Err(failed(&format!("HTTP {status}")));
  }
  let total = response.content_length();
  if total.is_some_and(|t| t > MAX_DOWNLOAD_BYTES) {
    return Err(too_large());
  }
  let mut file = tokio::fs::File::create(path).await.map_err(storage)?;
  let mut hasher = Sha256::new();
  let mut received = 0u64;
  let mut reported = 0u64;
  progress(0, total);
  let mut body = response.bytes_stream();
  while let Some(chunk) = body.next().await {
    let chunk = chunk.map_err(|e| failed(&e))?;
    received += chunk.len() as u64;
    if received > MAX_DOWNLOAD_BYTES {
      return Err(too_large());
    }
    hasher.update(&chunk);
    file.write_all(&chunk).await.map_err(storage)?;
    if received - reported >= PROGRESS_STEP {
      progress(received, total);
      reported = received;
    }
  }
  file.flush().await.map_err(storage)?;
  progress(received, total);
  Ok(hex(&hasher.finalize()))
}

/// Take the executable and the data files out of the archive at its top
/// level, and nothing else.
fn extract(archive: &Path, dest: &Path) -> Result<(), DialError> {
  let file = std::fs::File::open(archive).map_err(storage)?;
  let mut zip =
    zip::ZipArchive::new(std::io::BufReader::new(file)).map_err(|_| broken_archive())?;
  std::fs::create_dir_all(dest).map_err(storage)?;
  let mut found_exe = false;
  for index in 0..zip.len() {
    let mut entry = zip.by_index(index).map_err(|_| broken_archive())?;
    let name = entry.name().map_err(|_| broken_archive())?.into_owned();
    let is_exe = name == exe_name();
    if !is_exe && !DATA_FILES.contains(&name.as_str()) {
      continue;
    }
    let out_path = dest.join(&name);
    let mut out = std::fs::File::create(&out_path).map_err(storage)?;
    std::io::copy(&mut entry, &mut out).map_err(storage)?;
    if is_exe {
      found_exe = true;
      #[cfg(unix)]
      {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&out_path, std::fs::Permissions::from_mode(0o755))
          .map_err(storage)?;
      }
    }
  }
  if found_exe {
    Ok(())
  } else {
    Err(broken_archive())
  }
}

/// `xray version` must run and name the pinned version.
async fn check_runs(exe: &Path) -> Result<(), DialError> {
  let mut command = hidden_command(exe);
  command.arg("version");
  let output = capture_async(command, VERSION_TIMEOUT).await.map_err(|e| {
    DialError::new(
      DialErrorKind::Unsupported,
      format!("The downloaded Xray core does not run on this computer: {e}."),
    )
  })?;
  let text = output.stdout_text();
  if output.success() && text.contains(&format!("Xray {VERSION}")) {
    Ok(())
  } else {
    Err(DialError::new(
      DialErrorKind::Unsupported,
      "The downloaded Xray core does not run on this computer.",
    ))
  }
}

/// Folders a failed or stopped install left behind.
async fn remove_staging(root: &Path) {
  let Ok(mut entries) = tokio::fs::read_dir(root).await else {
    return;
  };
  while let Ok(Some(entry)) = entries.next_entry().await {
    if entry.file_name().to_string_lossy().starts_with(".staging-") {
      let _ = tokio::fs::remove_dir_all(entry.path()).await;
    }
  }
}

/// Earlier versions, once the pinned one is in place. A core still running
/// from one of them keeps its files until it stops on Windows; the next
/// install removes them.
async fn remove_other_versions(root: &Path) {
  let Ok(mut entries) = tokio::fs::read_dir(root).await else {
    return;
  };
  while let Ok(Some(entry)) = entries.next_entry().await {
    let name = entry.file_name().to_string_lossy().into_owned();
    if name != VERSION && version_order(&name).is_some() {
      let _ = tokio::fs::remove_dir_all(entry.path()).await;
    }
  }
}

/// `bytes` random bytes in hex. `None` when the system has no randomness.
pub(super) fn random_hex(bytes: usize) -> Option<String> {
  let mut buf = vec![0u8; bytes];
  getrandom::fill(&mut buf).ok()?;
  Some(hex(&buf))
}

fn hex(bytes: &[u8]) -> String {
  let mut out = String::with_capacity(bytes.len() * 2);
  for byte in bytes {
    let _ = write!(out, "{byte:02x}");
  }
  out
}

fn storage(e: std::io::Error) -> DialError {
  DialError::new(
    DialErrorKind::Unsupported,
    format!("Could not write the Xray core to the data folder: {e}."),
  )
}

fn broken_archive() -> DialError {
  DialError::new(
    DialErrorKind::Protocol,
    "The downloaded Xray core archive is not complete.",
  )
}

fn too_large() -> DialError {
  DialError::new(
    DialErrorKind::Protocol,
    "The Xray core download is larger than expected. Nothing was installed.",
  )
}

#[cfg(test)]
mod tests {
  use super::*;
  use std::io::Write as _;

  #[test]
  fn every_supported_platform_has_one_pinned_asset() {
    for (os, arch) in [
      ("macos", "aarch64"),
      ("macos", "x86_64"),
      ("linux", "x86_64"),
      ("linux", "aarch64"),
      ("windows", "x86_64"),
      ("windows", "aarch64"),
    ] {
      let asset = asset_for(os, arch).unwrap();
      assert_eq!(asset.sha256.len(), 64);
      assert!(asset.sha256.bytes().all(|b| b.is_ascii_hexdigit()));
      assert!(asset.file.ends_with(".zip"));
    }
    assert!(asset_for("linux", "riscv64").is_none());
    assert!(asset_for("freebsd", "x86_64").is_none());
  }

  #[test]
  fn installed_prefers_the_pinned_version_then_the_newest() {
    let data = tempfile::tempdir().unwrap();
    assert_eq!(installed(data.path()), None);
    let root = cores_dir(data.path());
    for version in ["1.8.4", "25.1.30", ".staging-ab", "9.9"] {
      std::fs::create_dir_all(root.join(version)).unwrap();
      std::fs::write(root.join(version).join(exe_name()), b"").unwrap();
    }
    // A folder without the executable does not count.
    std::fs::create_dir_all(root.join("30.1.1")).unwrap();
    let (version, exe) = installed(data.path()).unwrap();
    assert_eq!(version, "25.1.30");
    assert!(exe.ends_with(exe_name()));

    std::fs::create_dir_all(root.join(VERSION)).unwrap();
    std::fs::write(root.join(VERSION).join(exe_name()), b"").unwrap();
    assert_eq!(installed(data.path()).unwrap().0, VERSION);
  }

  #[test]
  fn extract_takes_only_the_core_and_its_data() {
    let dir = tempfile::tempdir().unwrap();
    let archive = dir.path().join("core.zip");
    {
      let mut zip = zip::ZipWriter::new(std::fs::File::create(&archive).unwrap());
      let options = zip::write::SimpleFileOptions::default();
      for name in [exe_name(), "geoip.dat", "LICENSE", "../escape", "sub/xray"] {
        zip.start_file(name, options).unwrap();
        zip.write_all(name.as_bytes()).unwrap();
      }
      zip.finish().unwrap();
    }
    let dest = dir.path().join("out");
    extract(&archive, &dest).unwrap();
    let mut names: Vec<String> = std::fs::read_dir(&dest)
      .unwrap()
      .map(|e| e.unwrap().file_name().into_string().unwrap())
      .collect();
    names.sort();
    let mut expected = vec![exe_name().to_string(), "geoip.dat".to_string()];
    expected.sort();
    assert_eq!(names, expected);
    assert!(!dir.path().join("escape").exists());
    #[cfg(unix)]
    {
      use std::os::unix::fs::PermissionsExt;
      let mode = std::fs::metadata(dest.join(exe_name()))
        .unwrap()
        .permissions()
        .mode();
      assert_eq!(mode & 0o111, 0o111);
    }
  }

  #[test]
  fn extract_refuses_an_archive_without_the_core() {
    let dir = tempfile::tempdir().unwrap();
    let archive = dir.path().join("core.zip");
    {
      let mut zip = zip::ZipWriter::new(std::fs::File::create(&archive).unwrap());
      zip
        .start_file("README.md", zip::write::SimpleFileOptions::default())
        .unwrap();
      zip.finish().unwrap();
    }
    assert!(extract(&archive, &dir.path().join("out")).is_err());
    std::fs::write(&archive, b"not a zip").unwrap();
    assert!(extract(&archive, &dir.path().join("out2")).is_err());
  }
}
