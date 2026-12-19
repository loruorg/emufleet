/** Wire types for eco mode and the live view limit (`src-tauri/src/eco`). */

export interface EcoSettings {
  /** Lower the priority of devices that no window shows. */
  ecoMode: boolean;
  /** The live view frame rate limit of each device, by device id. */
  fpsLimits: Record<string, number>;
}

/** What a running device gets from the host. */
export type EcoLevel = "normal" | "background";

/** The `device-eco` event, and one row of `eco_levels`. */
export interface DeviceLevel {
  id: string;
  level: EcoLevel;
}

/** The limits `set_device_fps_limit` takes, besides no limit (`null`). */
export const FPS_LIMITS = [24, 15, 10, 5, 1] as const;
