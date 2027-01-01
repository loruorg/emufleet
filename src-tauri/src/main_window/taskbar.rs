//! The large icon of the main window on Windows. The task bar shows it.
//!
//! The window has only a small one, for its title bar. Without a large one,
//! the task bar can show the picture of a program that has no icon.

#![expect(unsafe_code, reason = "Windows has no other call for this icon")]

use tauri::{Runtime, WebviewWindow};
use windows::Win32::Foundation::{LPARAM, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
  GetSystemMetrics, ICON_BIG, IMAGE_ICON, LR_SHARED, LoadImageW, SM_CXICON, SM_CYICON,
  SendMessageW, WM_SETICON,
};
use windows::core::PCWSTR;

/// The number that the build gives the icon in the program.
const ICON: usize = 32512;

/// Call it on the thread of the window.
pub fn show_icon<R: Runtime>(window: &WebviewWindow<R>) -> tauri::Result<()> {
  let window = window.hwnd()?;
  // SAFETY: the name is a number and no pointer, which Windows allows for an
  // icon of a program. `LR_SHARED` leaves the icon to Windows, so it lives as
  // long as the program. The window is alive, because `hwnd` found it.
  unsafe {
    let program = GetModuleHandleW(None).map_err(std::io::Error::from)?;
    let icon = LoadImageW(
      Some(program.into()),
      PCWSTR(ICON as *const u16),
      IMAGE_ICON,
      GetSystemMetrics(SM_CXICON),
      GetSystemMetrics(SM_CYICON),
      LR_SHARED,
    )
    .map_err(std::io::Error::from)?;
    SendMessageW(
      window,
      WM_SETICON,
      Some(WPARAM(ICON_BIG as usize)),
      Some(LPARAM(icon.0 as isize)),
    );
  }
  Ok(())
}
