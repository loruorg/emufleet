import type { DeviceStatus } from "@/types/device";

/**
 * True while a device owns an emulator: booting, running, stopping or not
 * responding. Such a device can be stopped, and its AVD files are in use.
 */
export function isActiveStatus(status: DeviceStatus): boolean {
  return (
    status === "booting" ||
    status === "running" ||
    status === "stopping" ||
    status === "not_responding"
  );
}
