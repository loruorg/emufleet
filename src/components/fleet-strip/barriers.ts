import type {
  BootBarrier,
  DeviceStatus,
  DeviceStatusEvent,
} from "@/types/device";

/**
 * The four barriers an emulator crosses, bottom of the ladder first.
 *
 * The backend computes all four on every poll and names the stuck one in
 * `stalled_at`. The device screen's live ladder and its Boot section draw them.
 */
export const BARRIERS: readonly BootBarrier[] = [
  "transport",
  "system_boot",
  "boot_animation",
  "package_manager",
] as const;

/** Short i18n keys, in ladder order. */
export const BARRIER_KEYS: Record<BootBarrier, string> = {
  transport: "strip.barriers.transport",
  system_boot: "strip.barriers.systemBoot",
  boot_animation: "strip.barriers.bootAnimation",
  package_manager: "strip.barriers.packageManager",
};

/** Whether each barrier has been passed, in ladder order (bottom first). */
export function barrierStates(
  event: DeviceStatusEvent | null | undefined,
  status: DeviceStatus,
): boolean[] {
  const boot = event?.boot;
  if (boot) {
    return [
      boot.transport_online,
      boot.system_boot_completed,
      boot.boot_animation_stopped,
      boot.package_manager_ready,
    ];
  }
  // No report yet. A device the backend calls running has crossed all four by
  // definition; anything else has crossed none that we can prove.
  const passed = status === "running";
  return [passed, passed, passed, passed];
}

/**
 * The barriers as a bit mask: bit `i` is set when barrier `i` is passed. A
 * number, so a view can hold the whole ladder as one stable value.
 */
export function barrierMask(
  event: DeviceStatusEvent | null | undefined,
  status: DeviceStatus,
): number {
  return barrierStates(event, status).reduce(
    (mask, passed, index) => (passed ? mask | (1 << index) : mask),
    0,
  );
}

/**
 * The first barrier not passed, in ladder order, or `BARRIERS.length` when
 * all are. This is the one a boot waits on. The count of passed barriers is
 * not: a later barrier can pass before an earlier one.
 */
export function firstPending(mask: number): number {
  for (let index = 0; index < BARRIERS.length; index += 1) {
    if ((mask & (1 << index)) === 0) return index;
  }
  return BARRIERS.length;
}

/** How many barriers are passed, 0…4. */
export function barrierScore(
  event: DeviceStatusEvent | null | undefined,
  status: DeviceStatus,
): number {
  return barrierStates(event, status).filter(Boolean).length;
}

/**
 * The tone a barrier's fill is drawn in, wherever a ladder is drawn.
 *
 * A crossed barrier wears the running tone on every device, because crossing
 * one is a finished thing. The barrier still being worked on wears the
 * device's status tone, and a stalled one the error tone, which in this
 * monochrome ramp is the loudest value after the signal.
 */
export function barrierTone(options: {
  passed: boolean;
  stalled: boolean;
  status: DeviceStatus;
}): string {
  if (options.stalled) return "var(--error)";
  if (options.passed) return "var(--running)";
  return statusTone(options.status);
}

/** The index of the stalled barrier in ladder order, or `-1`. */
export function stalledIndex(
  event: DeviceStatusEvent | null | undefined,
): number {
  if (!event?.stalled_at) return -1;
  // A refused host key holds the device at the first rung.
  if (event.stalled_at === "unauthorized") return 0;
  return BARRIERS.indexOf(event.stalled_at);
}

/**
 * The tone for a status mark: a ladder rung, a glyph. It ranks; it never
 * shouts. Not safe for text: set text in `--muted` or a `*-ink` token.
 */
function statusTone(status: DeviceStatus): string {
  switch (status) {
    case "running":
      return "var(--running)";
    case "booting":
    case "stopping":
      return "var(--booting)";
    case "error":
    case "not_responding":
      return "var(--error)";
    default:
      return "var(--stopped)";
  }
}
