/**
 * Fixture answers for the macro commands. `?macros=recording` starts with
 * Checkout QA recording; `?macros=playing` starts with a macro playing on
 * three devices.
 */

import { emit } from "@tauri-apps/api/event";

import type { Backend } from "@/dev/backend";
import type {
  DeviceRun,
  Macro,
  MacroDraft,
  MacroRecording,
  MacroRun,
  MacroStep,
  PlayOptions,
  PlayTarget,
} from "@/types/macros";

type Args = Record<string, unknown> | undefined;

const ago = (seconds: number) =>
  new Date(Date.now() - seconds * 1000).toISOString();

const LOGIN: MacroStep[] = [
  { kind: "launchApp", package: "com.example.checkout", delayMs: 0 },
  { kind: "wait", ms: 1500, delayMs: 0 },
  { kind: "tap", x: 0.5, y: 0.42, delayMs: 300 },
  { kind: "text", text: "qa@example.com", delayMs: 250 },
  { kind: "key", key: "TAB", longPress: false, times: 1, delayMs: 120 },
  { kind: "text", text: "hunter2", delayMs: 200 },
  { kind: "tap", x: 0.5, y: 0.61, delayMs: 400 },
  { kind: "screenshot", delayMs: 1200 },
];

const FARM: MacroStep[] = [
  { kind: "tap", x: 0.82, y: 0.9, delayMs: 200 },
  { kind: "longPress", x: 0.5, y: 0.55, holdMs: 900, delayMs: 350 },
  {
    kind: "swipe",
    x: 0.5,
    y: 0.78,
    toX: 0.5,
    toY: 0.3,
    durationMs: 280,
    delayMs: 400,
  },
  { kind: "touch", phase: "down", x: 0.2, y: 0.7, finger: 0, delayMs: 600 },
  { kind: "touch", phase: "move", x: 0.35, y: 0.6, finger: 0, delayMs: 40 },
  { kind: "touch", phase: "up", x: 0.42, y: 0.66, finger: 0, delayMs: 40 },
  { kind: "key", key: "BACK", longPress: false, times: 1, delayMs: 500 },
];

const SCROLL: MacroStep[] = [
  { kind: "scroll", x: 0.5, y: 0.7, toX: 0.5, toY: 0.3, delayMs: 300 },
  { kind: "wait", ms: 2000, delayMs: 0 },
  { kind: "shell", command: "input keyevent HOME", delayMs: 100 },
];

function seed(): Macro[] {
  const make = (
    id: string,
    name: string,
    steps: MacroStep[],
    shortcut: string | null,
  ): Macro => ({
    id,
    name,
    steps,
    shortcut,
    createdAt: ago(86_400 * 3),
    updatedAt: ago(3600),
  });
  return [
    make("m-farm", "Daily farm loop", FARM, "Ctrl+Shift+1"),
    make("m-login", "Sign in to checkout", LOGIN, "Ctrl+Shift+2"),
    make("m-feed", "Scroll the feed", SCROLL, null),
  ];
}

export function macroHandlers(
  backend: Backend,
): Record<string, (args: Args) => unknown> {
  const params =
    typeof window === "undefined"
      ? new URLSearchParams()
      : new URLSearchParams(window.location.search);
  const scene = params.get("macros");
  let macros = backend.devices.length > 0 ? seed() : [];
  const recordings: MacroRecording[] =
    scene === "recording"
      ? [{ deviceId: "checkout", startedAt: ago(14), events: 23, full: false }]
      : [];
  const runs: MacroRun[] = [];
  const timers = new Map<string, number>();

  const sorted = () => [...macros].sort((a, b) => a.name.localeCompare(b.name));

  const publishLibrary = () => void emit("macro-library", sorted());

  const play = (macro: Macro, deviceIds: string[], options: PlayOptions) => {
    const loops = options.repeat.mode === "times" ? options.repeat.count : null;
    const run: MacroRun = {
      id: `run-${runs.length + 1}`,
      macroId: macro.id,
      macroName: macro.name,
      options,
      startedAt: new Date().toISOString(),
      devices: deviceIds.map((deviceId, index) => ({
        deviceId,
        state: "playing",
        loopIndex: index === 0 ? 1 : 0,
        stepIndex: (index * 2) % macro.steps.length,
        stepCount: macro.steps.length,
        loops,
        error: null,
      })),
    };
    runs.unshift(run);
    const send = (device: DeviceRun) =>
      void emit("macro-device", {
        runId: run.id,
        macroId: macro.id,
        macroName: macro.name,
        device,
      });
    // After the mock IPC is in place: the first run starts with the backend.
    window.setTimeout(() => {
      for (const device of run.devices) send(device);
      // Step through the macro, a step each 700 ms, until stopped.
      for (const device of run.devices) {
        const timer = window.setInterval(() => {
          if (device.state !== "playing") return;
          device.stepIndex += 1;
          if (device.stepIndex >= device.stepCount) {
            device.stepIndex = 0;
            device.loopIndex += 1;
            if (loops !== null && device.loopIndex >= loops) {
              device.state = "done";
              device.loopIndex = loops - 1;
              device.stepIndex = device.stepCount - 1;
              window.clearInterval(timer);
            }
          }
          send({ ...device });
        }, 700);
        timers.set(`${run.id}:${device.deviceId}`, timer);
      }
    }, 0);
    return run;
  };

  if (scene === "playing") {
    play(macros[0], ["checkout", "fold", "store"], {
      speed: 1,
      repeat: { mode: "times", count: 5 },
      gapMs: 0,
    });
  }

  const running = () =>
    backend.devices
      .filter((device) => device.status === "running")
      .map((device) => device.id);

  return {
    macro_state: () => ({
      macros: sorted(),
      recordings,
      runs,
    }),
    list_macros: () => sorted(),
    save_macro: (args) => {
      const draft = args?.draft as MacroDraft;
      const now = new Date().toISOString();
      const existing = macros.find((item) => item.id === draft.id);
      const saved: Macro = {
        id: existing?.id ?? `m-${Date.now()}`,
        name: draft.name,
        steps: draft.steps,
        shortcut: draft.shortcut ?? null,
        createdAt: existing?.createdAt ?? now,
        updatedAt: now,
      };
      macros = [...macros.filter((item) => item.id !== saved.id), saved];
      publishLibrary();
      return saved;
    },
    delete_macro: (args) => {
      macros = macros.filter((item) => item.id !== args?.id);
      publishLibrary();
      return null;
    },
    export_macro: () => null,
    import_macro: () => {
      throw new Error("Import needs the app.");
    },
    start_macro_recording: (args) => {
      recordings.push({
        deviceId: String(args?.deviceId),
        startedAt: new Date().toISOString(),
        events: 0,
        full: false,
      });
      void emit("macro-recording", recordings);
      return recordings;
    },
    stop_macro_recording: (args) => {
      const at = recordings.findIndex((r) => r.deviceId === args?.deviceId);
      if (at >= 0) recordings.splice(at, 1);
      void emit("macro-recording", recordings);
      const now = new Date().toISOString();
      const saved: Macro = {
        id: `m-${Date.now()}`,
        name: String(args?.name ?? "Recording"),
        steps: FARM.slice(0, 4),
        shortcut: null,
        createdAt: now,
        updatedAt: now,
      };
      macros = [...macros, saved];
      publishLibrary();
      return saved;
    },
    cancel_macro_recording: (args) => {
      const at = recordings.findIndex((r) => r.deviceId === args?.deviceId);
      if (at >= 0) recordings.splice(at, 1);
      void emit("macro-recording", recordings);
      return null;
    },
    play_macro: (args) => {
      const macro = macros.find((item) => item.id === args?.macroId);
      if (!macro) throw new Error("There is no such macro.");
      const target = args?.target as PlayTarget;
      const ids = target.kind === "devices" ? target.deviceIds : running();
      return play(macro, ids, args?.options as PlayOptions);
    },
    stop_macro: (args) => {
      const only = (args?.deviceIds as string[] | null) ?? null;
      let count = 0;
      for (const run of runs) {
        for (const device of run.devices) {
          if (device.state !== "playing") continue;
          if (only && !only.includes(device.deviceId)) continue;
          device.state = "stopped";
          count += 1;
          window.clearInterval(timers.get(`${run.id}:${device.deviceId}`));
          void emit("macro-device", {
            runId: run.id,
            macroId: run.macroId,
            macroName: run.macroName,
            device: { ...device },
          });
        }
      }
      return count;
    },
  };
}
