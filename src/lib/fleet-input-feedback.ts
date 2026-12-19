import type { InputOutcome } from "@/types/stream";

/** Transport delivery is evidence of sending input, never of a guest result. */
export function inputReachedDevice(
  outcome: InputOutcome,
  deviceId: string,
): boolean {
  return outcome.delivered.some((delivery) => delivery.deviceId === deviceId);
}
