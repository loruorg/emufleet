/**
 * A fake backend for `next dev` in a plain browser. It answers the commands
 * the screens call with fixture data and emits the events a real run would.
 * Scenes (`?scene=`) pick the state: a library of apps, a fresh install, a
 * setup in progress or one of its failures. `?old=1` adds emulators of an
 * earlier version to Settings.
 */

import { compatHandlers } from "@/dev/compat";
import { connectHandlers } from "@/dev/connect";
import { phoneHandlers } from "@/dev/phones";
import { routeHandlers } from "@/dev/routes";

export type Scene =
  | "apps"
  | "fresh"
  | "downloading"
  | "fail-disk"
  | "fail-offline"
  | "fail-download"
  | "empty";

type Args = Record<string, unknown> | undefined;

export interface Backend {
  scene: Scene;
  /** Freeze setup downloads at this share, for still captures. */
  hold: number | null;
  /** Download speed multiplier (`?speed=`), for motion captures. */
  speed: number;
  invoke: (cmd: string, args: Args) => Promise<unknown>;
}

const DATA_FOLDER = "/Users/dev/Library/Application Support/emufleet";

const unhandled = new Set<string>();

export function createBackend(scene: Scene, params: URLSearchParams): Backend {
  const holdParam = params.get("hold");
  const backend: Backend = {
    scene,
    hold: holdParam ? Number(holdParam) : scene === "downloading" ? 0.46 : null,
    speed: Number(params.get("speed") ?? 1) || 1,
    invoke: async () => null,
  };
  let old = params.has("old")
    ? { bytes: 38_200_000_000, folder: `${DATA_FOLDER}/devices` }
    : null;

  const handlers: Record<string, (args: Args) => unknown> = {
    ...compatHandlers(backend, params),
    ...phoneHandlers(backend, params),
    ...connectHandlers(),
    ...routeHandlers(),
    data_folder: () => DATA_FOLDER,
    dropped_folder: (args) => {
      const path = String(args?.path);
      return /\.[a-z0-9]+$/i.test(path) ? null : path;
    },
    old_emulators: () => old,
    delete_old_emulators: () => {
      old = null;
      return null;
    },
    updater_check: () => null,
    "plugin:app|version": () => "0.4.0",
    "plugin:dialog|open": (args) => {
      const options = args?.options as { directory?: boolean } | undefined;
      return options?.directory
        ? "/Users/dev/Documents/Shared"
        : ["/Users/dev/Downloads/puzzle.apk"];
    },
  };

  backend.invoke = async (cmd, args) => {
    const handler = handlers[cmd];
    if (handler) return handler(args);
    if (!cmd.startsWith("plugin:") && !unhandled.has(cmd)) {
      unhandled.add(cmd);
      console.debug(`[dev] unhandled command ${cmd}`, args);
    }
    return null;
  };

  return backend;
}
