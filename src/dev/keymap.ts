/**
 * Fixture answers for game controls: one saved Shooter profile for the app
 * in front of every device.
 */

import { pickProfile } from "@/components/keymap/model";
import { templateControls } from "@/components/keymap/templates";
import type { KeymapProfile, Keymaps } from "@/types/keymap";

type Args = Record<string, unknown> | undefined;

const GAME = "com.example.arena";

export function keymapHandlers(): Record<string, (args: Args) => unknown> {
  const keymaps: Keymaps = {
    profiles: [
      {
        id: "shooter",
        name: "Arena",
        package: GAME,
        deviceId: null,
        controls: templateControls("shooter"),
        updatedAt: new Date(0).toISOString(),
      },
    ],
    settings: { hints: "show" },
  };
  let serial = 0;

  return {
    list_keymaps: () => structuredClone(keymaps),
    save_keymap: (args) => {
      const profile = structuredClone(args?.profile as KeymapProfile);
      if (!profile.id) profile.id = `fixture-${(serial += 1)}`;
      profile.updatedAt = new Date().toISOString();
      keymaps.profiles = [
        ...keymaps.profiles.filter((p) => p.id !== profile.id),
        profile,
      ];
      return profile;
    },
    delete_keymap: (args) => {
      keymaps.profiles = keymaps.profiles.filter((p) => p.id !== args?.id);
      return null;
    },
    set_keymap_settings: (args) => {
      keymaps.settings = args?.settings as Keymaps["settings"];
      return keymaps.settings;
    },
    export_keymap: () => null,
    import_keymap: () => {
      throw new Error("Files are not read in the dev harness.");
    },
    keymap_foreground: (args) => ({
      package: GAME,
      profile: pickProfile(keymaps.profiles, String(args?.deviceId), GAME),
    }),
  };
}
