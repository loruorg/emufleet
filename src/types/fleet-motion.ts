/** The command being acknowledged, separately from the device's observed state. */
export type DeviceOperation =
  "start" | "stop" | "restart" | "rename" | "delete" | "screenshot";

export interface DeviceActionFeedback {
  operation: DeviceOperation;
  phase: "pending" | "complete";
}

/** A single explicit request to locate a device after creation. */
export interface FleetLocateRequest {
  readonly sequence: number;
  readonly deviceId: string;
}
