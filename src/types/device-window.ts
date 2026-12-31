/** What a device window shows (`src-tauri/src/windows/mod.rs`). */
export interface DeviceWindowTarget {
  deviceId: string;
  /** Start the device if it is stopped: the window was opened to launch it. */
  start: boolean;
  /** The desktop shows through the window around the screen. */
  floats: boolean;
  /** The page drags the edges of the window, not the system. */
  pageEdges: boolean;
  /**
   * How round the corners were that the device drew last time, as a share of
   * the short side of its screen.
   */
  corner: number | null;
}

/** What a device window keeps per device (`src-tauri/src/windows/prefs.rs`). */
export interface WindowPrefs {
  /** Always on top of other windows. */
  pinned: boolean;
  fullScreen: boolean;
}

/** Sent to the main window to show a device with all its controls. */
export interface ShowDevice {
  id: string;
  /** Open the editor of the game controls. */
  edit: boolean;
}
