/** Marketing version for an API level, for the line a person reads. */
const VERSIONS: Record<number, string> = {
  37: "17",
  36: "16",
  35: "15",
  34: "14",
  33: "13",
  32: "12L",
  31: "12",
  30: "11",
  29: "10",
  28: "9",
  27: "8.1",
  26: "8.0",
  25: "7.1",
  24: "7.0",
  23: "6.0",
  22: "5.1",
  21: "5.0",
};

/** `Android 16`, or `API 41` for a level this table does not know yet. */
export function androidName(api: number | string): string {
  const level = typeof api === "number" ? api : Number.parseInt(api, 10);
  const version = VERSIONS[level];
  return version ? `Android ${version}` : `API ${api}`;
}
