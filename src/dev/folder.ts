/** Fixture answers for the folder of an emulator, and the system's folder dialog. */

type Args = Record<string, unknown> | undefined;

export function folderHandlers(): Record<string, (args: Args) => unknown> {
  return {
    dropped_folder: (args) => {
      const path = String(args?.path);
      return /\.\w+$/.test(path) ? null : path;
    },
    "plugin:dialog|open": (args) =>
      (args?.options as { directory?: boolean } | undefined)?.directory
        ? "/Users/dev/Pictures/Holiday"
        : null,
  };
}
