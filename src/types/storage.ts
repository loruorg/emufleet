/** What `src-tauri/src/commands/storage.rs` answers. */

/**
 * Emulators that EmuFleet 0.3 and before left on the disk.
 *
 * - `data_folder()` -> string. The folder that has all data of EmuFleet.
 * - `old_emulators()` -> OldEmulators or null, when there are none.
 * - `delete_old_emulators()` -> void. For good, so ask first. Rejects with a
 *   sentence while an emulator still saves.
 */
export interface OldEmulators {
  bytes: number;
  /** The folder with them, to show. */
  folder: string;
}
