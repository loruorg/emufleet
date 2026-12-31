/**
 * The folder of this computer that an emulator has (`src-tauri/src/folder`).
 * In Android it is `/sdcard/Computer`, and both sides stay the same while the
 * emulator runs.
 */

export type FolderStatus =
  /** Nothing to tell. */
  | { kind: "idle" }
  | {
      kind: "copying";
      done: number;
      total: number;
      bytes: number;
      totalBytes: number;
    }
  /** The folder is not there, for example on a disk that is not connected. */
  | { kind: "gone" }
  | { kind: "denied" }
  /** It had files and has none now. They are still in Android. */
  | { kind: "empty" }
  | { kind: "tooMany"; limit: number }
  /** Waits for a yes before a large first copy. */
  | { kind: "large"; bytes: number; free: number }
  | { kind: "full"; count: number }
  /** Names that one side cannot store. */
  | { kind: "names"; count: number; names: string[] }
  | { kind: "unread"; count: number; names: string[] }
  /** Deleted in Android, but this computer has no trash for them. */
  | { kind: "staying"; count: number; names: string[] };

export interface DeviceFolder {
  deviceId: string;
  path: string | null;
  androidPath: string;
  status: FolderStatus;
}

/** Sent with a `DeviceFolder` when it changes. */
export const DEVICE_FOLDER_EVENT = "device-folder";
