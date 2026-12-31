/**
 * Fixture answers for the folder of an emulator, and the system's folder
 * dialog. `?folder=copying|one|gone|denied|empty|many|large|huge|full|names|unread|staying`
 * shows the running device's folder in that state.
 */

import { emit } from "@tauri-apps/api/event";

import type { Listing } from "@/types/apps";
import {
  DEVICE_FOLDER_EVENT,
  type DeviceFolder,
  type FolderStatus,
} from "@/types/folder";

type Args = Record<string, unknown> | undefined;

const STATES: Record<string, FolderStatus> = {
  idle: { kind: "idle" },
  copying: {
    kind: "copying",
    done: 12,
    total: 48,
    bytes: 31e6,
    totalBytes: 210e6,
  },
  one: {
    kind: "copying",
    done: 0,
    total: 1,
    bytes: 430e6,
    totalBytes: 1e9,
  },
  gone: { kind: "gone" },
  denied: { kind: "denied" },
  empty: { kind: "empty" },
  many: { kind: "tooMany", limit: 50_000 },
  large: { kind: "large", bytes: 12.4e9, free: 41e9 },
  huge: { kind: "large", bytes: 12.4e9, free: 4.1e9 },
  full: { kind: "full", count: 31 },
  names: {
    kind: "names",
    count: 5,
    names: [
      "Notes/What next?.txt",
      "Meeting: Monday.docx",
      "a very long file name with a question that does not end here at all?.txt",
      "4.txt:",
      "5.txt:",
    ],
  },
  unread: { kind: "unread", count: 1, names: ["Taxes/2024.pdf"] },
  staying: { kind: "staying", count: 1, names: ["Photo.jpg"] },
};

const FILES: Record<string, Listing> = {
  "/sdcard": {
    kind: "folder",
    path: "/sdcard",
    truncated: false,
    entries: ["Computer", "DCIM", "Download", "Movies", "Music", "Pictures"]
      .map((name) => ({ name, folder: true }))
      .concat([{ name: "recovery-log.txt", folder: false }]),
  },
};

export function folderHandlers(
  params: URLSearchParams,
): Record<string, (args: Args) => unknown> {
  const shown = params.get("folder");
  const folders = new Map<string, DeviceFolder>();
  const of = (args: Args): DeviceFolder => {
    const deviceId = String(args?.id);
    return (
      folders.get(deviceId) ?? {
        deviceId,
        path: shown ? "/Users/dev/Pictures/Holiday" : null,
        androidPath: "/sdcard/Computer",
        status: STATES[shown ?? "idle"] ?? { kind: "idle" },
      }
    );
  };
  const keep = (folder: DeviceFolder) => {
    folders.set(folder.deviceId, folder);
    void emit(DEVICE_FOLDER_EVENT, folder);
    return folder;
  };
  return {
    device_folder: of,
    set_device_folder: (args) =>
      keep({
        ...of(args),
        path: (args?.path as string | null) ?? null,
        status: { kind: "idle" },
      }),
    confirm_device_folder: (args) =>
      keep({ ...of(args), status: { kind: "idle" } }),
    dropped_folder: (args) => {
      const path = String(args?.path);
      return /\.\w+$/.test(path) ? null : path;
    },
    list_guest_folder: (args) => {
      const path = String(args?.path);
      return (
        FILES[path] ?? { kind: "folder", path, truncated: false, entries: [] }
      );
    },
    push_file: (args) =>
      String(args?.localPath).includes("exists") && !args?.overwrite
        ? { status: "exists", path: String(args?.localPath) }
        : { status: "done", files: 1, bytes: 2_400_000 },
    pull_file: () => ({ status: "done", files: 1, bytes: 2_400_000 }),
    "plugin:dialog|open": (args) => {
      const options = args?.options as
        | { directory?: boolean; multiple?: boolean }
        | undefined;
      if (options?.directory) return "/Users/dev/Pictures/Summer";
      return options?.multiple
        ? ["/Users/dev/a.pdf", "/Users/dev/exists.pdf"]
        : null;
    },
    "plugin:dialog|save": () => "/Users/dev/Downloads/recovery-log.txt",
  };
}
