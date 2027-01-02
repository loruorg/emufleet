/**
 * Fake phones for `next dev`.
 *
 * `?phones=` picks the state, and several names work together, for example
 * `?phones=changed,moving`:
 *
 * - `one`, `many`: one phone, or one of each model
 * - `bare`: the first phone has no apps, and the others have some
 * - `long`: names of every length and script
 * - `changed`: the first phone has changed values, and some do not fit it
 * - `unseen`: values that apps do not see yet
 * - `full`: the first phone has files, contacts, messages, calls and events
 * - `moving`: the first phone follows a track
 * - `mobile`, `offline`, `routed`: how the first phone is connected
 * - `refuses`: every change is refused
 * - `unread`: the phones cannot be read
 *
 * Without a state there are three phones, and the first one has most apps.
 */

import { emit } from "@tauri-apps/api/event";
import { modelName } from "@/components/phones/names";
import type { Backend } from "@/dev/backend";
import { library } from "@/dev/compat";
import { COUNTRIES, MODELS, PLACES } from "@/dev/phone-catalog";
import { mergeChanges } from "@/hooks/phones-model";
import { COMPAT_APP_EVENT, COMPAT_REMOVED_EVENT } from "@/types/compat";
import {
  isListed,
  PHONE_EVENT,
  PHONE_MOVE_EVENT,
  PHONE_REMOVED_EVENT,
  type Phone,
  type PhoneChanges,
  type PhoneDevice,
  type PhoneFailure,
  type PhoneModel,
  type PhoneTrack,
} from "@/types/phones";

type Args = Record<string, unknown> | undefined;

const sleep = (ms: number) => new Promise((done) => setTimeout(done, ms));
const DAY = 86_400_000;
const GIB = 1024 ** 3;

const LIVE = [
  "battery",
  "place",
  "network",
  "region",
  "clock",
  "files",
  "contacts",
  "messages",
  "calls",
  "calendar",
  "apps",
];

const fail = (
  kind: PhoneFailure["kind"],
  message: string,
  path: string | null = null,
): PhoneFailure => ({ kind, message, path });

const digits = (length: number) =>
  Array.from({ length }, () => Math.floor(Math.random() * 10)).join("");
const hex = (length: number) =>
  Array.from({ length }, () =>
    Math.floor(Math.random() * 16).toString(16),
  ).join("");
const mac = () =>
  Array.from({ length: 6 }, () => hex(2).toUpperCase()).join(":");

function imei(): string {
  const body = `35${digits(12)}`;
  const sum = [...body].reduce((total, digit, index) => {
    const value = Number(digit) * (index % 2 === 1 ? 2 : 1);
    return total + (value > 9 ? value - 9 : value);
  }, 0);
  return `${body}${(10 - (sum % 10)) % 10}`;
}

/** Everything that an app reads from a phone of this model. */
function makeDevice(model: PhoneModel, country: string): PhoneDevice {
  const code = model.name.toLowerCase().replaceAll(/[^a-z0-9]+/g, "");
  const brand = model.maker.toLowerCase();
  const incremental = digits(8);
  const width = 1080;
  const height = Math.round((width * model.front.height) / model.front.width);
  return {
    identity: {
      brand,
      manufacturer: model.maker,
      model: model.name,
      device: code,
      product: code,
      board: code,
      hardware: code,
      platform: "zuma",
      soc_manufacturer: model.processor.split(" ")[0],
      soc_model: model.processor.split(" ").slice(1).join(" "),
      bootloader: `${code}-14.5-11677881`,
      radio: "g5300i-240308-240405-B-11677889",
      serial: digits(6) + hex(8).toUpperCase(),
      android_id: hex(16),
      name: model.name,
    },
    build: {
      id: model.build,
      display: `${model.build}.${incremental}`,
      incremental,
      security_patch: "2024-02-05",
      time: Date.UTC(2024, 0, 18, 2, 11),
      type: "user",
      tags: "release-keys",
      fingerprint: `${brand}/${code}/${code}:14/${model.build}/${incremental}:user/release-keys`,
      first_api_level: 34,
      kernel_release: "5.15.131-android14-11-g055a5f4b8b1a-ab11348461",
      properties: {
        system: { "ro.build.characteristics": "nosdcard" },
        vendor: { "ro.vendor.build.security_patch": "2024-02-05" },
      },
    },
    processor: {
      abis: ["arm64-v8a", "armeabi-v7a", "armeabi"],
      cores: [
        {
          implementer: "0x41",
          part: "0xd46",
          min_khz: 324_000,
          max_khz: 1_704_000,
        },
        {
          implementer: "0x41",
          part: "0xd46",
          min_khz: 324_000,
          max_khz: 1_704_000,
        },
        {
          implementer: "0x41",
          part: "0xd4d",
          min_khz: 402_000,
          max_khz: 2_367_000,
        },
        {
          implementer: "0x41",
          part: "0xd4e",
          min_khz: 500_000,
          max_khz: 2_914_000,
        },
      ],
      features: ["fp", "asimd", "aes", "pmull", "sha1", "sha2", "crc32"],
    },
    memory: {
      total_bytes: 7_854_530_560,
      available_bytes: 3_221_225_472,
      is_low_ram: false,
      heap_growth_limit_mb: 256,
      heap_size_mb: 512,
      storage_total_bytes: 110 * GIB,
      storage_free_bytes: 74 * GIB,
    },
    graphics: {
      vendor: "ARM",
      renderer: "Mali-G715",
      version: "OpenGL ES 3.2 v1.r44p1-01eac0.3a2b9f5f61",
      extensions: [
        "GL_EXT_debug_marker",
        "GL_ARM_rgba8",
        "GL_ARM_mali_shader_binary",
        "GL_OES_depth24",
        "GL_OES_depth_texture",
        "GL_OES_EGL_image",
        "GL_OES_texture_npot",
        "GL_KHR_debug",
      ],
      limits: { GL_MAX_TEXTURE_SIZE: 16_383, GL_MAX_VIEWPORT_DIMS: 16_383 },
      vulkan: {
        name: "Mali-G715",
        vendor_id: 5045,
        device_id: 2_952_790_016,
        driver_version: 184_549_377,
        api_version: "1.3.247",
      },
    },
    screen: {
      width,
      height,
      density: 420,
      x_dpi: 428.6,
      y_dpi: 429.1,
      refresh_rate: 120,
      refresh_rates: [60, 120],
      cutout: { left: 0, top: 118, right: 0, bottom: 0 },
      status_bar_height: 118,
      navigation_bar_height: 63,
      corner_radius: 102,
      hdr: ["hlg", "hdr10", "hdr10_plus"],
      is_wide_color: true,
      brightness: 128,
      is_on_timeout_ms: 30_000,
    },
    battery: {
      percent: 82,
      status: "discharging",
      plugged: "none",
      health: "good",
      temperature: 27.4,
      voltage_mv: 4_124,
      current_ma: -312,
      capacity_mah: 4_575,
      cycles: 74,
      technology: "Li-ion",
      is_power_save: false,
    },
    place: {
      latitude: PLACES[country][0],
      longitude: PLACES[country][1],
      altitude: 38,
      accuracy: 5,
      vertical_accuracy: 3,
      speed: 0,
      bearing: 0,
      providers: ["gps", "network", "fused"],
      is_on: true,
      satellites: 14,
    },
    network: {
      kind: "wifi",
      is_vpn: false,
      is_metered: false,
      is_airplane: false,
      addresses: ["192.168.1.23/24", "fe80::4c1b:36ff:fe12:9ad0/64"],
      gateway: "192.168.1.1",
      dns: ["192.168.1.1"],
      wifi: {
        ssid: "FRITZ!Box 7590",
        bssid: mac(),
        frequency_mhz: 5_180,
        rssi_dbm: -52,
        mac_address: mac(),
        link_mbps: 866,
        standard: "ax",
        security: "wpa3",
        nearby: [
          {
            ssid: "Vodafone-8A31",
            bssid: mac(),
            frequency_mhz: 2_437,
            rssi_dbm: -71,
          },
          {
            ssid: "o2-WLAN42",
            bssid: mac(),
            frequency_mhz: 5_500,
            rssi_dbm: -79,
          },
        ],
      },
      mobile: {
        type: "5g",
        signal_dbm: -92,
        is_roaming: false,
        cell: {
          mcc: "262",
          mnc: "01",
          area: 5_126,
          id: 26_385_411,
          physical_id: 214,
          channel: 1_300,
        },
      },
    },
    sim: {
      state: "ready",
      ...simOf(country, null),
      imei: [imei(), imei()],
      iccid: `8949${digits(15)}`,
      number: `+4915${digits(9)}`,
      slots: 2,
    },
    sensors: [
      [
        "accelerometer",
        "LSM6DSV Accelerometer",
        "STMicro",
        78.4,
        [0.02, 0.11, 9.79],
      ],
      ["gyroscope", "LSM6DSV Gyroscope", "STMicro", 34.9, [0.001, -0.002, 0]],
      [
        "magnetic_field",
        "MMC5633 Magnetometer",
        "memsic",
        3_000,
        [-12.4, 4.1, -38.8],
      ],
      ["light", "TMD3719 Ambient Light", "AMS", 65_535, [212]],
      ["pressure", "BMP581 Pressure", "Bosch", 1_100, [1_009.3]],
      ["proximity", "TMD3719 Proximity", "AMS", 5, [5]],
      ["step_counter", "Step Counter", "Google", 4_294_967_296, [6_214]],
    ].map(([type, name, vendor, range, values]) => ({
      type: `android.sensor.${type}`,
      name: String(name),
      vendor: String(vendor),
      version: 1,
      range: Number(range),
      resolution: 0.002,
      power_ma: 0.17,
      min_delay_us: 2_404,
      max_delay_us: 1_000_000,
      is_wake_up: type === "proximity",
      values: values as number[],
      noise: 0.004,
    })),
    cameras: [
      {
        facing: "back",
        orientation: 90,
        width: 4_080,
        height: 3_072,
        focal_lengths: [6.9],
        apertures: [1.68],
        sensor_width: 9.8,
        sensor_height: 7.4,
        has_flash: true,
        level: "level_3",
      },
      {
        facing: "front",
        orientation: 270,
        width: 3_648,
        height: 2_736,
        focal_lengths: [2.74],
        apertures: [2.2],
        has_flash: false,
        level: "full",
      },
    ],
    codecs: [
      {
        name: "c2.exynos.h264.decoder",
        types: ["video/avc"],
        is_encoder: false,
        is_hardware: true,
        max_width: 8_192,
        max_height: 4_320,
      },
      {
        name: "c2.google.av1.decoder",
        types: ["video/av01"],
        is_encoder: false,
        is_hardware: true,
      },
      {
        name: "c2.android.aac.encoder",
        types: ["audio/mp4a-latm"],
        is_encoder: true,
        is_hardware: false,
      },
    ],
    audio: {
      sample_rate: 48_000,
      frames_per_buffer: 192,
      has_low_latency: true,
      has_pro: true,
      is_headset_plugged: false,
      volumes: {
        music: 8,
        ring: 5,
        alarm: 6,
        notification: 5,
        voice_call: 4,
        system: 5,
      },
    },
    bluetooth: {
      is_on: true,
      address: mac(),
      paired: [{ name: "Car", address: mac(), kind: "car" }],
    },
    features: {
      "android.hardware.nfc": true,
      "android.hardware.fingerprint": true,
      "android.hardware.camera.flash": true,
      "android.hardware.vulkan.version": 4_206_592,
      "android.hardware.telephony": true,
    },
    apps: [],
    settings: {
      global: { adb_enabled: "0", development_settings_enabled: "0" },
      secure: {
        location_mode: "3",
        default_input_method: "com.google.android.inputmethod.latin",
      },
      system: { screen_brightness: "128", time_12_24: "24" },
    },
    region: regionOf(country),
    clock: { offset_ms: 0, started_at: Date.now() - 3.4 * DAY },
    web: {},
    files: [],
    contacts: [],
    messages: [],
    calls: [],
    calendar: [],
  };
}

function countryOf(code: string) {
  const found = COUNTRIES.find((entry) => entry.code === code);
  if (!found) throw fail("not_found", "This country is not in the list.");
  return found;
}

function simOf(country: string, operator: string | null) {
  const { operators } = countryOf(country);
  const chosen =
    operators.find((entry) => entry.code === operator) ?? operators[0];
  return {
    operator: chosen.code,
    operator_name: chosen.name,
    country: country.toLowerCase(),
    imsi: (chosen.code + digits(10)).slice(0, 15),
  };
}

function regionOf(country: string): PhoneDevice["region"] {
  const { locales, timeZones } = countryOf(country);
  return {
    locale: locales[0],
    time_zone: timeZones[0],
    is_24_hour: country !== "US",
    font_scale: 1,
  };
}

const LONG_NAMES = [
  "The phone that I use for the accounts of my grandmother in Regensburg",
  "Donaudampfschifffahrtsgesellschaftskapitän",
  "仕事用の携帯電話",
  "هاتف العمل",
  "X",
];

/** A walk through Berlin that looks like a recorded one. */
function walk(): [number, number][] {
  return Array.from({ length: 160 }, (_, step) => {
    const part = step / 159;
    return [
      52.52 - 0.016 * part + 0.0022 * Math.sin(part * 17),
      13.376 + 0.062 * part + 0.0026 * Math.cos(part * 11),
    ];
  });
}

interface Way {
  points: [number, number][];
  timer: number;
}

export function phoneHandlers(
  backend: Backend,
  params: URLSearchParams,
): Record<string, (args: Args) => unknown> {
  const asked = new Set(
    (params.get("phones") ?? "").split(",").filter(Boolean),
  );
  const has = (name: string) => asked.has(name);
  const phones = new Map<string, Phone>();
  const first = new Map<string, PhoneDevice>();
  const ways = new Map<string, Way>();
  let serial = 0;

  const appsOn = (id: string) =>
    [...library.values()].filter((app) => app.phoneId === id);

  const make = (
    model: PhoneModel,
    name: string | null,
    country: string,
  ): Phone => {
    serial += 1;
    const phone: Phone = {
      id: `phone-${serial}`,
      name: name ?? `${model.maker} ${model.name}`,
      modelId: model.id,
      createdAt: Date.now() - (30 - serial) * DAY,
      country,
      device: makeDevice(model, country),
      route: { kind: "computer" },
      followsRoute: true,
      movement: null,
      changed: [],
      live: LIVE,
      waiting: [],
      unseen: has("unseen")
        ? ["sensors", "graphics.vulkan", "contacts", "battery", "place"]
        : [],
    };
    phones.set(phone.id, phone);
    first.set(phone.id, structuredClone(phone.device));
    return phone;
  };

  const send = async (phone: Phone): Promise<Phone> => {
    await emit(PHONE_EVENT, structuredClone(phone));
    return structuredClone(phone);
  };
  const find = (args: Args): Phone => {
    const phone = phones.get(String(args?.id));
    if (!phone) throw fail("not_found", "This phone is not there any more.");
    return phone;
  };
  const allow = () => {
    if (has("refuses"))
      throw fail("disk_space", "The disk is full, so nothing was saved.");
  };

  /** An open app gets a value now, or it waits for the next start. */
  const wait = async (phone: Phone, paths: string[]) => {
    const late = paths.filter((path) => !isListed(phone.live, path));
    const open = appsOn(phone.id).filter((app) => app.state === "running");
    if (late.length === 0 || open.length === 0) return;
    phone.waiting = [...new Set([...phone.waiting, ...late])];
    for (const app of open) {
      app.needsRestart = true;
      await emit(COMPAT_APP_EVENT, structuredClone(app));
    }
  };

  const pathsOf = (change: unknown, above: string[] = []): string[] =>
    typeof change === "object" && change !== null && !Array.isArray(change)
      ? Object.entries(change).flatMap(([key, part]) =>
          pathsOf(part, [...above, key]),
        )
      : [above.join(".")];

  const nullsOf = (change: unknown, above: string[] = []): string[][] =>
    change === null
      ? [above]
      : typeof change === "object" && !Array.isArray(change)
        ? Object.entries(change as object).flatMap(([key, part]) =>
            nullsOf(part, [...above, key]),
          )
        : [];

  const apply = (phone: Phone, change: PhoneChanges) => {
    const old = first.get(phone.id);
    const back = nullsOf(change);
    phone.device = mergeChanges(phone.device, change);
    for (const path of back) {
      let from = old as unknown as Record<string, unknown>;
      let to = phone.device as unknown as Record<string, unknown>;
      for (const key of path.slice(0, -1)) {
        from = (from?.[key] ?? {}) as Record<string, unknown>;
        to = to[key] as Record<string, unknown>;
      }
      const last = path[path.length - 1];
      if (from?.[last] === undefined) delete to[last];
      else to[last] = structuredClone(from[last]);
    }
    followUp(phone, change);
    const gone = new Set(back.map((path) => path.join(".")));
    phone.changed = [...new Set([...phone.changed, ...pathsOf(change)])].filter(
      (path) => !gone.has(path),
    );
  };

  /** Values that come from others, as the backend makes them. */
  const followUp = (phone: Phone, change: PhoneChanges) => {
    const { battery, network, sim, identity, build } = phone.device;
    if (change.battery && !phone.changed.includes("battery.status"))
      battery.status =
        battery.plugged === "none"
          ? "discharging"
          : battery.percent >= 100
            ? "full"
            : "charging";
    if (change.battery?.status) battery.status = change.battery.status;
    network.is_metered = network.kind === "mobile";
    if (change.sim?.operator) {
      const country = COUNTRIES.find((entry) =>
        entry.operators.some(({ code }) => code === sim.operator),
      );
      if (country) Object.assign(sim, simOf(country.code, sim.operator));
    }
    if (!change.build?.fingerprint)
      build.fingerprint = `${identity.brand}/${identity.product}/${identity.device}:14/${build.id}/${build.incremental}:${build.type}/${build.tags}`;
  };

  const goTo = (
    phone: Phone,
    country: string,
    operator: string | null,
    keepsPlace: boolean,
  ) => {
    const { code } = countryOf(country);
    const moves = phone.country !== code;
    phone.country = code;
    const { device } = phone;
    device.sim = { ...device.sim, ...simOf(code, operator) };
    device.network.mobile.cell.mcc = device.sim.operator.slice(0, 3);
    if (!moves) return;
    device.region = {
      ...device.region,
      ...regionOf(code),
      font_scale: device.region.font_scale,
    };
    if (!keepsPlace) {
      const [latitude, longitude] = PLACES[code];
      device.place = { ...device.place, latitude, longitude };
    }
  };

  const stop = (id: string) => {
    window.clearInterval(ways.get(id)?.timer);
  };
  const run = (phone: Phone) => {
    stop(phone.id);
    const way = ways.get(phone.id);
    if (!way) return;
    way.timer = window.setInterval(() => {
      const { movement } = phone;
      if (movement?.state !== "playing") return stop(phone.id);
      movement.elapsed = Math.min(
        movement.total,
        movement.elapsed + movement.speed,
      );
      step(phone);
      if (movement.elapsed >= movement.total) {
        movement.state = "finished";
        stop(phone.id);
      }
      void emit(PHONE_MOVE_EVENT, {
        id: phone.id,
        place: { ...phone.device.place },
        movement: { ...movement },
      });
    }, 1000);
  };
  const step = (phone: Phone) => {
    const way = ways.get(phone.id);
    const { movement } = phone;
    if (!way || !movement) return;
    const at =
      (movement.elapsed / Math.max(1, movement.total)) *
      (way.points.length - 1);
    const from = way.points[Math.floor(at)];
    const to = way.points[Math.min(way.points.length - 1, Math.floor(at) + 1)];
    const part = at - Math.floor(at);
    const north = to[0] - from[0];
    const east = (to[1] - from[1]) * Math.cos((from[0] * Math.PI) / 180);
    phone.device.place = {
      ...phone.device.place,
      latitude: from[0] + north * part,
      longitude: from[1] + (to[1] - from[1]) * part,
      speed: movement.distance / Math.max(1, movement.total),
      bearing:
        north === 0 && east === 0
          ? phone.device.place.bearing
          : ((Math.atan2(east, north) * 180) / Math.PI + 360) % 360,
    };
  };
  const follow = (
    phone: Phone,
    track: PhoneTrack,
    speed: number,
    repeat: boolean,
  ) => {
    const points =
      track.kind === "points"
        ? Array.from({ length: 50 }, (_, index): [number, number] => {
            const [from, to] = [
              track.points[0],
              track.points.at(-1) ?? track.points[0],
            ];
            const part = index / 49;
            return [
              from[0] + (to[0] - from[0]) * part,
              from[1] + (to[1] - from[1]) * part,
            ];
          })
        : walk();
    const meters = points.slice(1).reduce((sum, point, index) => {
      const before = points[index];
      const east =
        (point[1] - before[1]) * Math.cos((point[0] * Math.PI) / 180);
      return sum + Math.hypot(point[0] - before[0], east) * 111_200;
    }, 0);
    ways.set(phone.id, { points, timer: 0 });
    phone.movement = {
      file: track.kind === "file" ? track.file : null,
      name: null,
      state: "playing",
      speed,
      repeat,
      elapsed: 0,
      total: Math.max(
        10,
        meters / (track.kind === "points" ? track.meters_per_second : 1.4),
      ),
      distance: meters,
    };
    step(phone);
    run(phone);
  };

  const seed = () => {
    const byId = (id: string) =>
      MODELS.find((model) => model.id === id) ?? MODELS[0];
    if (has("many")) for (const model of MODELS) make(model, null, "DE");
    else if (has("long"))
      for (const [index, name] of LONG_NAMES.entries())
        make(MODELS[index * 3], name, "DE");
    else {
      make(byId("google-pixel-8"), null, "DE");
      if (!has("one")) {
        make(byId("xiaomi-14"), "Work", "FR");
        make(byId("samsung-galaxy-s24-ultra"), "Tokyo", "JP");
      }
    }
    const phone = [...phones.values()][0];
    if (has("changed"))
      apply(phone, {
        battery: { percent: 14 },
        identity: { brand: "samsung", model: "SM-S921B" },
        sim: { operator: "44010" },
        region: { time_zone: "Asia/Tokyo" },
        web: {
          user_agent:
            "Mozilla/5.0 (Linux; Android 14; K) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Mobile Safari/537.36",
        },
      });
    if (has("full")) {
      const now = Date.now();
      apply(phone, {
        files: [
          {
            path: "/sdcard/DCIM/Camera/beach.jpg",
            file: "/Users/dev/Pictures/beach.jpg",
          },
          {
            path: "/sdcard/DCIM/Camera/receipt 2026-11-30 (scan).png",
            file: "/Users/dev/Pictures/receipt.png",
          },
          {
            path: "/sdcard/Download/ticket.pdf",
            file: "/Users/dev/ticket.pdf",
          },
          { path: "/proc/version", text: "Linux version 5.15.131" },
          { path: "/system/bin/su", is_missing: true },
        ],
        cameras: phone.device.cameras.map((camera) =>
          camera.facing === "back"
            ? { ...camera, view: "/Users/dev/Pictures/ticket code.png" }
            : camera,
        ),
        contacts: [
          {
            name: "Ada Example",
            numbers: ["+49 30 555 0101"],
            emails: ["ada@example.org"],
          },
          {
            name: "Ben Example",
            numbers: ["+49 30 555 0102", "+49 30 555 0103"],
            emails: [],
          },
        ],
        messages: [
          {
            number: "+49 30 555 0101",
            text: "Your code is 448 201. Do not tell it to anyone.",
            at: now - 600_000,
            is_sent: false,
            is_read: false,
          },
          {
            number: "+49 30 555 0102",
            text: "On my way",
            at: now - DAY,
            is_sent: true,
            is_read: true,
          },
        ],
        calls: [
          {
            number: "+49 30 555 0102",
            at: now - 3_600_000,
            seconds: 184,
            kind: "incoming",
          },
          {
            number: "+49 30 555 0199",
            at: now - 2 * DAY,
            seconds: 0,
            kind: "missed",
          },
        ],
        calendar: [
          {
            title: "Dentist",
            starts_at: now + DAY,
            ends_at: now + DAY + 3_600_000,
            is_all_day: false,
            place: "Torstraße 1, Berlin",
          },
        ],
        apps: [
          {
            package: "com.android.vending",
            name: "Google Play Store",
            version_name: "43.1.19",
            is_system: true,
          },
          { package: "org.example.bank" },
        ],
      });
    }
    if (has("mobile")) phone.device.network.kind = "mobile";
    if (has("offline")) phone.device.network.kind = "none";
    if (has("routed")) phone.route = { kind: "route", routeId: "berlin" };
    if (has("moving")) {
      follow(
        phone,
        { kind: "file", file: "/Users/dev/Tracks/Tiergarten.gpx" },
        1,
        false,
      );
      if (phone.movement) phone.movement.elapsed = phone.movement.total * 0.42;
      step(phone);
    }
  };
  seed();

  const changed = async (phone: Phone, paths: string[]) => {
    await wait(phone, paths);
    return send(phone);
  };

  return {
    phones: () => {
      if (has("unread"))
        throw fail("other", "The file phones.json is damaged.");
      return structuredClone([...phones.values()]);
    },
    phone_models: () => MODELS,
    phone_countries: () => COUNTRIES,
    phone_create: async (args) => {
      await sleep(350 / backend.speed);
      allow();
      const model = MODELS.find((entry) => entry.id === args?.modelId);
      if (!model) throw fail("not_found", "This model is not in the catalog.");
      const same = [...phones.values()].filter(
        (phone) => phone.modelId === model.id,
      ).length;
      const phone = make(
        model,
        same > 0 ? `${model.maker} ${model.name} ${same + 1}` : null,
        "DE",
      );
      phone.createdAt = Date.now();
      return send(phone);
    },
    phone_rename: async (args) => {
      const phone = find(args);
      allow();
      phone.name =
        String(args?.name ?? "").trim() ||
        modelName(
          MODELS.find((model) => model.id === phone.modelId) ?? null,
          phone,
        );
      return send(phone);
    },
    phone_change: async (args) => {
      const phone = find(args);
      await sleep(120);
      allow();
      const change = (args?.device ?? {}) as PhoneChanges;
      const android = change.identity?.android_id;
      if (typeof android === "string" && !/^[0-9a-f]{16}$/.test(android))
        throw fail(
          "invalid",
          "An Android ID has 16 digits from 0 to 9 and a to f.",
          "identity.android_id",
        );
      const rate = change.screen?.refresh_rate;
      if (
        typeof rate === "number" &&
        !phone.device.screen.refresh_rates.includes(rate)
      )
        throw fail(
          "invalid",
          "screen.refresh_rate must be one of screen.refresh_rates.",
          "screen.refresh_rate",
        );
      apply(phone, change);
      return changed(phone, pathsOf(change));
    },
    phone_reset: async (args) => {
      const phone = find(args);
      allow();
      const paths = phone.changed;
      phone.device = structuredClone(first.get(phone.id) ?? phone.device);
      phone.changed = [];
      return changed(phone, paths);
    },
    phone_set_country: async (args) => {
      const phone = find(args);
      await sleep(200);
      allow();
      goTo(
        phone,
        String(args?.country),
        (args?.operator as string | null) ?? null,
        args?.keepsPlace === true,
      );
      return changed(phone, ["sim"]);
    },
    phone_new_identifiers: async (args) => {
      const phone = find(args);
      await sleep(200);
      allow();
      const { device } = phone;
      device.identity.serial = digits(6) + hex(8).toUpperCase();
      device.identity.android_id = hex(16);
      device.sim.imei = [imei(), imei()];
      device.network.wifi.mac_address = mac();
      return changed(phone, ["identity", "sim"]);
    },
    phone_duplicate: async (args) => {
      const old = find(args);
      await sleep(300);
      allow();
      const model = MODELS.find((entry) => entry.id === old.modelId);
      const phone = make(model ?? MODELS[0], `${old.name} 2`, old.country);
      phone.createdAt = Date.now();
      phone.changed = [...old.changed];
      if (args?.withApps === true)
        for (const app of appsOn(old.id)) {
          const copy = {
            ...structuredClone(app),
            id: `${app.id}-${phone.id}`,
            phoneId: phone.id,
            state: "stopped" as const,
            failure: null,
          };
          library.set(copy.id, copy);
          await emit(COMPAT_APP_EVENT, copy);
        }
      return send(phone);
    },
    phone_remove: async (args) => {
      const phone = find(args);
      await sleep(200);
      allow();
      stop(phone.id);
      for (const app of appsOn(phone.id)) {
        library.delete(app.id);
        await emit(COMPAT_REMOVED_EVENT, app.id);
      }
      phones.delete(phone.id);
      if (phones.size === 0) await send(make(MODELS[0], null, "DE"));
      await emit(PHONE_REMOVED_EVENT, phone.id);
      return null;
    },
    phone_set_route: async (args) => {
      const phone = find(args);
      await sleep(args?.follows === true ? 900 : 200);
      allow();
      phone.route = args?.route as Phone["route"];
      phone.followsRoute = args?.follows === true;
      if (phone.followsRoute && phone.route.kind === "route")
        goTo(phone, "US", null, false);
      return changed(phone, []);
    },
    phone_follow_route: async (args) => {
      const phone = find(args);
      await sleep(900);
      allow();
      return changed(phone, []);
    },
    phone_move: async (args) => {
      const phone = find(args);
      allow();
      follow(
        phone,
        args?.track as PhoneTrack,
        Number(args?.speed ?? 1),
        args?.repeat === true,
      );
      return send(phone);
    },
    phone_movement: async (args) => {
      const phone = find(args);
      allow();
      if (args?.action === "stop") {
        stop(phone.id);
        ways.delete(phone.id);
        phone.movement = null;
        phone.device.place.speed = 0;
      } else if (phone.movement) {
        if (phone.movement.state === "finished") phone.movement.elapsed = 0;
        phone.movement.state = args?.action === "pause" ? "paused" : "playing";
        if (typeof args?.speed === "number") phone.movement.speed = args.speed;
        run(phone);
      }
      return send(phone);
    },
    phone_track: (args) => ways.get(String(args?.id))?.points ?? [],
  };
}
