/** `host_limits_cmd`: what this computer allows one new device. */
export interface HostLimits {
  /** The most RAM one device may have here, in MB; `null` when unknown. */
  ram_max_mb: number | null;
  cores_max: number;
  host_ram_mb: number | null;
  host_threads: number | null;
}
