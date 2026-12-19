"use client";

/**
 * The device-state commands.
 *
 * This is the distilled half of the widget bar. A panel is worth having when
 * the value is a range you scrub or a shape you read; it is dead weight when
 * the action is one fixed thing you do twenty times a day. "Set battery to 15
 * percent", "drop the signal", "fold the device" belong in the palette, not
 * behind three disclosures, and putting them here is what keeps the inspector
 * to five sections instead of five panels of buttons.
 */

import { invoke } from "@tauri-apps/api/core";
import type { TFunction } from "i18next";
import { toast } from "sonner";

import { commands } from "@/components/command-palette/registry";
import { heldText } from "@/components/inspector/state/sensors-physical";
import { G } from "@/components/inspector/state/sensors-tilt";
import {
  batteryChannel,
  cellularChannel,
  errorText,
  fingerChannel,
  networkChannel,
  postureChannel,
  rotationChannel,
  routeChannel,
  sensorChannel,
} from "@/hooks/use-device-state";
import type { Device } from "@/types/device";
import type { RouteStatus } from "@/types/geo";
import type {
  FingerOutcome,
  PostureState,
  RotationState,
} from "@/types/sensors";
import type { BatteryState, NetworkState, RadioState } from "@/types/state";

/** Every entry here needs a live console, which is a running device. */
function running(device: Device | null): boolean {
  return device !== null && device.status === "running" && device.port > 0;
}

export function useDeviceStateCommands(t: TFunction) {
  commands.useRegister(
    [
      /* ---------------------------------------------------------- battery */
      battery(t, "state.battery.full", 200, "commands.batteryFull", {
        capacity: 100,
      }),
      battery(t, "state.battery.low", 201, "commands.batteryLow", {
        capacity: 15,
      }),
      battery(t, "state.battery.critical", 202, "commands.batteryCritical", {
        capacity: 1,
      }),
      battery(t, "state.battery.acOn", 203, "commands.chargerOn", {
        acOnline: true,
      }),
      battery(t, "state.battery.acOff", 204, "commands.chargerOff", {
        acOnline: false,
      }),

      /* ---------------------------------------------------------- network */
      link(t, "state.network.lte", 210, "commands.networkLte", "lte"),
      link(t, "state.network.edge", 211, "commands.networkEdge", "edge"),
      link(t, "state.network.full", 212, "commands.networkFull", "unlimited"),

      /* --------------------------------------------------------- cellular */
      signal(t, "state.cellular.signalFull", 220, "commands.signalFull", 4),
      signal(t, "state.cellular.signalNone", 221, "commands.signalNone", 0),
      registration(
        t,
        "state.cellular.roaming",
        222,
        "commands.roaming",
        "roaming",
      ),
      registration(t, "state.cellular.home", 223, "commands.home", "home"),

      /* ---------------------------------------------------------- sensors */
      {
        id: "state.sensors.rotate",
        group: "device" as const,
        scope: "device" as const,
        order: 230,
        icon: "sensors" as const,
        title: t("deviceState.commands.rotate"),
        keywords: ["orientation", "landscape", "portrait", "turn", "screen"],
        enabled: (ctx) => running(ctx.device),
        run: async (ctx) => {
          const device = ctx.device;
          if (!device) return;
          ctx.close();
          try {
            const next = await invoke<RotationState>("rotate_device", {
              deviceId: device.id,
            });
            rotationChannel.put(device.id, next);
            sayHeld(t, next);
          } catch (error) {
            fail(t, error);
          }
        },
      },
      {
        id: "state.sensors.autoRotate",
        group: "device" as const,
        scope: "device" as const,
        order: 230.5,
        icon: "sensors" as const,
        title: t("deviceState.commands.autoRotate"),
        keywords: ["orientation", "rotation", "screen", "auto-rotate"],
        // Offered only when the device said auto-rotate holds its screen.
        enabled: (ctx) => running(ctx.device) && autoRotateOff(ctx.device),
        run: async (ctx) => {
          const device = ctx.device;
          if (!device) return;
          ctx.close();
          try {
            const next = await invoke<RotationState>("enable_auto_rotate", {
              deviceId: device.id,
            });
            rotationChannel.put(device.id, next);
            sayHeld(t, next);
          } catch (error) {
            fail(t, error);
          }
        },
      },
      {
        id: "state.sensors.fold",
        group: "device" as const,
        scope: "device" as const,
        order: 231,
        icon: "fold" as const,
        title: t("deviceState.commands.fold"),
        keywords: ["hinge", "posture", "closed", "foldable"],
        enabled: (ctx) => running(ctx.device) && foldable(ctx.device),
        run: async (ctx) => {
          const device = ctx.device;
          if (!device) return;
          ctx.close();
          try {
            const next = await invoke<PostureState>("fold_device", {
              deviceId: device.id,
            });
            postureChannel.put(device.id, next);
          } catch (error) {
            fail(t, error);
          }
        },
      },
      {
        id: "state.sensors.unfold",
        group: "device" as const,
        scope: "device" as const,
        order: 232,
        icon: "fold" as const,
        title: t("deviceState.commands.unfold"),
        keywords: ["hinge", "posture", "opened", "foldable"],
        enabled: (ctx) => running(ctx.device) && foldable(ctx.device),
        run: async (ctx) => {
          const device = ctx.device;
          if (!device) return;
          ctx.close();
          try {
            const next = await invoke<PostureState>("unfold_device", {
              deviceId: device.id,
            });
            postureChannel.put(device.id, next);
          } catch (error) {
            fail(t, error);
          }
        },
      },
      {
        id: "state.sensors.level",
        group: "device" as const,
        scope: "device" as const,
        order: 233,
        icon: "sensors" as const,
        title: t("deviceState.commands.levelSensors"),
        keywords: ["accelerometer", "tilt", "gravity", "flat", "zero"],
        enabled: (ctx) => running(ctx.device),
        run: async (ctx) => {
          const device = ctx.device;
          if (!device) return;
          ctx.close();
          try {
            await invoke("set_sensor", {
              deviceId: device.id,
              name: "acceleration",
              values: [0, G, 0],
            });
          } catch (error) {
            fail(t, error);
          }
        },
      },
      {
        id: "state.sensors.touchFinger",
        group: "device" as const,
        scope: "device" as const,
        order: 234,
        icon: "sensors" as const,
        title: t("deviceState.commands.touchFinger"),
        keywords: ["fingerprint", "biometric", "unlock", "enrol"],
        enabled: (ctx) => running(ctx.device),
        run: async (ctx) => {
          const device = ctx.device;
          if (!device) return;
          ctx.close();
          try {
            const outcome = await invoke<FingerOutcome>("touch_finger", {
              deviceId: device.id,
              fingerId: 1,
            });
            fingerChannel.put(device.id, outcome.state);
          } catch (error) {
            fail(t, error);
          }
        },
      },
      {
        id: "state.sensors.liftFinger",
        group: "device" as const,
        scope: "device" as const,
        order: 235,
        icon: "sensors" as const,
        title: t("deviceState.commands.liftFinger"),
        keywords: ["fingerprint", "biometric", "release"],
        enabled: (ctx) => running(ctx.device),
        run: async (ctx) => {
          const device = ctx.device;
          if (!device) return;
          ctx.close();
          try {
            const outcome = await invoke<FingerOutcome>("remove_finger", {
              deviceId: device.id,
            });
            fingerChannel.put(device.id, outcome.state);
          } catch (error) {
            fail(t, error);
          }
        },
      },

      /* --------------------------------------------------------- location */
      route(t, "state.location.play", 240, "commands.playRoute", "play_route", [
        "idle",
        "paused",
        "finished",
      ]),
      route(
        t,
        "state.location.pause",
        241,
        "commands.pauseRoute",
        "pause_route",
        ["playing"],
      ),
      route(t, "state.location.stop", 242, "commands.stopRoute", "stop_route", [
        "playing",
        "paused",
        "finished",
      ]),
    ],
    [t],
  );
}

/* -------------------------------------------------------------------------
 * Builders
 * ---------------------------------------------------------------------- */

function fail(t: TFunction, error: unknown) {
  toast.error(t("deviceState.common.writeFailed"), {
    description: errorText(error),
  });
}

/** Say so when the device turned and its screen did not. */
function sayHeld(t: TFunction, state: RotationState) {
  if (state.screen?.kind !== "held") return;
  const { stays, why } = heldText(t, state.screen);
  toast(stays, { description: why });
}

function autoRotateOff(device: Device | null): boolean {
  if (!device) return false;
  const screen = rotationChannel.peek(device.id).value?.screen;
  return screen?.kind === "held" && screen.reason === "autoRotateOff";
}

function foldable(device: Device | null): boolean {
  if (!device) return false;
  const overview = sensorChannel.peek(device.id).value;
  // Unknown until the sensors have been listed. The backend refuses a fold on
  // a device with no hinge, so an optimistic entry costs nothing.
  return overview ? overview.folding.foldable : true;
}

type Entry = Parameters<typeof commands.register>[0];

function battery(
  t: TFunction,
  id: string,
  order: number,
  key: string,
  patch: Record<string, unknown>,
): Entry {
  return {
    id,
    order,
    group: "device",
    scope: "device",
    icon: "battery",
    title: t(`deviceState.${key}`),
    keywords: ["battery", "charge", "power", "charger", "ac"],
    hint: (ctx) => {
      const value = ctx.device
        ? batteryChannel.peek(ctx.device.id).value
        : null;
      return value ? `${value.capacity}%` : null;
    },
    enabled: (ctx) => running(ctx.device),
    run: async (ctx) => {
      const device = ctx.device;
      if (!device) return;
      ctx.close();
      try {
        const next = await invoke<BatteryState>("set_battery", {
          deviceId: device.id,
          battery: patch,
        });
        batteryChannel.put(device.id, next);
      } catch (error) {
        fail(t, error);
      }
    },
  };
}

function link(
  t: TFunction,
  id: string,
  order: number,
  key: string,
  profile: string,
): Entry {
  return {
    id,
    order,
    group: "device",
    scope: "device",
    icon: "network",
    title: t(`deviceState.${key}`),
    keywords: ["network", "link", "speed", "latency", "shape", profile],
    hint: (ctx) => {
      const value = ctx.device
        ? networkChannel.peek(ctx.device.id).value
        : null;
      return value?.profile ? value.profile.toUpperCase() : null;
    },
    enabled: (ctx) => running(ctx.device),
    run: async (ctx) => {
      const device = ctx.device;
      if (!device) return;
      ctx.close();
      try {
        const next = await invoke<NetworkState>("set_network_profile", {
          deviceId: device.id,
          shaping: {
            speed: { kind: "profile", profile },
            delay: { kind: "profile", profile },
          },
        });
        networkChannel.put(device.id, next);
      } catch (error) {
        fail(t, error);
      }
    },
  };
}

function signal(
  t: TFunction,
  id: string,
  order: number,
  key: string,
  level: number,
): Entry {
  return {
    id,
    order,
    group: "device",
    scope: "device",
    icon: "network",
    title: t(`deviceState.${key}`),
    keywords: ["signal", "bars", "reception", "radio", "gsm"],
    enabled: (ctx) => running(ctx.device),
    run: async (ctx) => {
      const device = ctx.device;
      if (!device) return;
      ctx.close();
      try {
        const next = await invoke<RadioState>("set_signal", {
          deviceId: device.id,
          signal: { kind: "profile", level },
        });
        cellularChannel.put(device.id, next);
      } catch (error) {
        fail(t, error);
      }
    },
  };
}

function registration(
  t: TFunction,
  id: string,
  order: number,
  key: string,
  state: string,
): Entry {
  return {
    id,
    order,
    group: "device",
    scope: "device",
    icon: "network",
    title: t(`deviceState.${key}`),
    keywords: ["radio", "registration", "network", "sim", state],
    hint: (ctx) => {
      const value = ctx.device
        ? cellularChannel.peek(ctx.device.id).value
        : null;
      return value ? value.registration.voice : null;
    },
    enabled: (ctx) => running(ctx.device),
    run: async (ctx) => {
      const device = ctx.device;
      if (!device) return;
      ctx.close();
      try {
        const next = await invoke<RadioState>("set_cellular_state", {
          deviceId: device.id,
          cellular: { voice: state, data: state },
        });
        cellularChannel.put(device.id, next);
      } catch (error) {
        fail(t, error);
      }
    },
  };
}

function route(
  t: TFunction,
  id: string,
  order: number,
  key: string,
  command: string,
  from: readonly string[],
): Entry {
  return {
    id,
    order,
    group: "device",
    scope: "device",
    icon: "location",
    title: t(`deviceState.${key}`),
    keywords: ["route", "gpx", "kml", "kmz", "gps", "playback", "location"],
    hint: (ctx) => {
      const value = ctx.device ? routeChannel.peek(ctx.device.id).value : null;
      return value ? `${value.index}/${value.total}` : null;
    },
    enabled: (ctx) => {
      if (!running(ctx.device) || !ctx.device) return false;
      const value = routeChannel.peek(ctx.device.id).value;
      return value !== null && from.includes(value.state);
    },
    run: async (ctx) => {
      const device = ctx.device;
      if (!device) return;
      ctx.close();
      try {
        const next = await invoke<RouteStatus>(command, {
          deviceId: device.id,
        });
        routeChannel.put(device.id, next);
      } catch (error) {
        fail(t, error);
      }
    },
  };
}
