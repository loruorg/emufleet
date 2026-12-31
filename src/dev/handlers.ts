/**
 * Fixture answers for the commands behind the inspector, Library, Connect
 * and Settings. The fleet and setup commands are in `./backend`.
 */

import type { Backend } from "@/dev/backend";

type Args = Record<string, unknown> | undefined;

const ago = (seconds: number) =>
  new Date(Date.now() - seconds * 1000).toISOString();

const PACKAGES: [string, "user" | "system", number][] = [
  ["com.example.checkout", "user", 412],
  ["com.example.checkout.debug", "user", 413],
  ["dev.fleet.weather", "user", 88],
  ["org.sample.notes", "user", 31],
  ["com.android.settings", "system", 36],
  ["com.android.chrome", "system", 1210],
  ["com.android.systemui", "system", 36],
];

export function extraHandlers(
  backend: Backend,
): Record<string, (args: Args) => unknown> {
  return {
    get_battery: () => ({
      acOnline: false,
      status: "discharging",
      health: "good",
      present: true,
      capacity: 74,
    }),
    get_location: () => ({
      fix: {
        latitude: 38.7223,
        longitude: -9.1393,
        altitude: 42,
        satellites: 9,
        speedKnots: 0,
      },
      bearingDegrees: null,
      source: "manual",
      sentAt: ago(40),
    }),
    list_places: () => [
      {
        id: "p1",
        name: "Lisbon office",
        latitude: 38.7223,
        longitude: -9.1393,
        altitude: 42,
      },
      {
        id: "p2",
        name: "Porto warehouse",
        latitude: 41.1579,
        longitude: -8.6291,
        altitude: 80,
      },
      {
        id: "p3",
        name: "Madrid store",
        latitude: 40.4168,
        longitude: -3.7038,
        altitude: 650,
      },
    ],
    list_packages: (args) => {
      const filter = String(args?.filter ?? "third_party");
      return PACKAGES.filter(
        ([, origin]) =>
          filter === "all" ||
          (filter === "system" ? origin === "system" : origin === "user"),
      ).map(([name, origin, version], i) => ({
        name,
        apk_path: `/data/app/${name}-1/base.apk`,
        uid: 10190 + i,
        version_code: version,
        origin,
        enabled: true,
      }));
    },
    read_app_labels: (args) => {
      const names = (args?.packages ?? args?.names ?? []) as string[];
      const labels: Record<string, string> = {
        "com.example.checkout": "Checkout",
        "com.example.checkout.debug": "Checkout (debug)",
        "dev.fleet.weather": "Weather",
        "org.sample.notes": "Notes",
        "com.android.settings": "Settings",
        "com.android.chrome": "Browser",
        "com.android.systemui": "System UI",
      };
      return Object.fromEntries(
        (Array.isArray(names) ? names : []).map((name) => [
          name,
          labels[name] ?? name,
        ]),
      );
    },
    list_snapshots: (args) =>
      args?.deviceId === "baseline"
        ? []
        : [
            {
              name: "signed-in",
              isQuickboot: false,
              source: "both",
              sizeBytes: 612_000_000,
              createdAt: ago(3600 * 5),
              vmSizeBytes: 2_100_000_000,
              vmClock: "00:14:02",
              screenshotPath: null,
              hasRam: true,
              hasDiskState: true,
              diskStateBytes: 180_000_000,
            },
            {
              name: "cart-with-3-items",
              isQuickboot: false,
              source: "both",
              sizeBytes: 640_000_000,
              createdAt: ago(3600 * 2),
              vmSizeBytes: 2_100_000_000,
              vmClock: "00:21:40",
              screenshotPath: null,
              hasRam: true,
              hasDiskState: true,
              diskStateBytes: 184_000_000,
            },
          ],
    capture_history: () => [
      {
        kind: "screenshot",
        deviceId: "checkout",
        deviceLabel: "Checkout QA",
        capturedAt: ago(300),
        path: "/Users/dev/Pictures/EmuFleet/checkout-1.png",
        bytes: 812_000,
        width: 1280,
        height: 2856,
      },
      {
        kind: "screenshot",
        deviceId: "store",
        deviceLabel: "Store Screens",
        capturedAt: ago(900),
        path: "/Users/dev/Pictures/EmuFleet/store-1.png",
        bytes: 704_000,
        width: 1080,
        height: 2424,
      },
    ],
    logcat_status: () => null,
    list_guest_folder: (args) => ({
      kind: "folder",
      path: String(args?.path ?? "/sdcard/Download"),
      entries: [
        { name: "fixtures", folder: true },
        { name: "screenshots", folder: true },
        { name: "receipt-8841.pdf", folder: false },
        { name: "test-card.json", folder: false },
      ],
      truncated: false,
    }),
    disk_info: () => null,
    list_sync_groups: () => [],
    // A drop on an emulator is heard, and installs nothing here.
    plan_install_sources: () => ({ sets: [], ignored: [] }),
    egress_library: () => ({ proxies: [], vpns: [], assignments: [] }),
    integrations_list: () => [],
    list_instances: () => [],
    list_forwards: () => [],
    list_redirects: () => [],
    list_sensors: () => [],
    list_properties: () => [],
    list_crashes: () => [],
    list_network_profiles: () => [],
    list_tools_cmd: () =>
      backend.sdkReady
        ? [
            {
              package: "emulator",
              display_name: "Android Emulator",
              installed_revision: { major: 36, minor: 1, micro: 9 },
              available_revision: { major: 36, minor: 1, micro: 9 },
              update_available: false,
              license_id: "android-sdk-license",
            },
            {
              package: "platform-tools",
              display_name: "Android SDK Platform-Tools",
              installed_revision: { major: 36, minor: 0, micro: 0 },
              available_revision: { major: 36, minor: 0, micro: 0 },
              update_available: false,
              license_id: "android-sdk-license",
            },
          ]
        : [],
    host_limits_cmd: () => null,
  };
}
