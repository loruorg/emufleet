/// The release of BareAPK that runs Android apps on this computer.
const PROGRAM: &str = "src/compat/program.json";

fn main() {
  println!("cargo:rerun-if-changed={PROGRAM}");
  let is_release = std::env::var("PROFILE").is_ok_and(|profile| profile == "release");
  let pins = std::fs::read_to_string(PROGRAM).unwrap_or_default();
  if is_release && !pins.contains("\"sha256\"") {
    panic!("{PROGRAM} pins no files, so no Android app could start on this computer. Add them.");
  }
  tauri_build::build()
}
