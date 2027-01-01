/**
 * Android apps that run as programs of this computer, without an emulator.
 *
 * The shapes and names here are the contract between the interface and
 * `src-tauri/src/compat`. One entry of the library is one app on one phone with
 * its own data, so the same app on two phones is two entries. Its phone, in
 * `phones.ts`, has the internet route, the language and the rest of the device.
 */

export type CompatAppState = "stopped" | "starting" | "running" | "closing";

/** Where an app opens: in a window of its own, or on an emulator. */
export type CompatTarget =
  { kind: "computer" } | { kind: "device"; deviceId: string };

export interface CompatOptions {
  target: CompatTarget;
  /** A folder of this computer. The app sees it as `/sdcard/Computer`. */
  folder: string | null;
  theme: "system" | "light" | "dark";
  sound: boolean;
  /** Show the app's notifications as notifications of this computer. */
  notifications: boolean;
  microphone: boolean;
  /** Let adb connect to the app, and with it Appium and Android Studio. */
  adb: boolean;
}

export type CompatFailureKind =
  /** The Android files are missing or old: run setup. */
  | "setup_needed"
  /** The app has machine code for a processor type that needs a download. */
  | "missing_abi"
  /**
   * The app was not made for the processor of that phone, so it does not go
   * there. `phoneIds` names the phones that it runs on.
   */
  | "wrong_processor"
  /** The app needs something that only an emulator has. */
  | "unsupported"
  | "not_an_app"
  | "crashed"
  | "network"
  | "disk_space"
  | "cancelled"
  /** The files of the app are gone. */
  | "not_found"
  /** The folder that the app shares is not there. */
  | "folder_missing"
  /** The emulator that the app opens in is not there any more. */
  | "device_missing"
  /** The proxy or VPN of its phone is gone or does not work. */
  | "route_missing"
  /** The user has to install a browser for the web pages of the app. */
  | "browser_missing"
  | "other";

export interface CompatFailure {
  kind: CompatFailureKind;
  message: string;
  /** For `missing_abi`: the type to pass to `compat_setup`. */
  abi: string | null;
  /** For `wrong_processor`: the phones of the user that the app runs on. */
  phoneIds: string[];
  /** A stack trace or log lines, for a report. */
  detail: string | null;
}

export interface CompatApp {
  id: string;
  /** The phone that it is on: `Phone.id`. */
  phoneId: string;
  /** The app's own name, or the one the user gave. */
  name: string;
  package: string;
  version: string;
  versionCode: number;
  /** A `data:image/png` URL. Null until the app has drawn it. */
  icon: string | null;
  /** The app's files and its data, in bytes. Null when it is not known. */
  sizeBytes: number | null;
  addedAt: number;
  lastOpenedAt: number | null;
  state: CompatAppState;
  /** What the app needs is still on its way, so it cannot open yet. */
  settingUp: boolean;
  options: CompatOptions;
  /** Where adb finds the app while it is open. Null when it may not connect. */
  adbAddress: string | null;
  /**
   * The app is open, and a changed option or a value of its phone waits for the
   * next start.
   */
  needsRestart: boolean;
  /** Why the last start failed or the app ended by itself. Null after a good start. */
  failure: CompatFailure | null;
}

export type CompatAdded = {
  app: CompatApp;
  outcome: "added" | "updated" | "exists";
};

/** The files of one drop, by app. */
export interface CompatPlan {
  /** One list for each app: a base and its splits, or one archive. */
  apps: string[][];
  /** Files that are no app. */
  ignored: string[];
}

export type CompatSetupStage =
  "program" | "download" | "verify" | "unpack" | "prepare";

/** The state of setup, as `compat_status` returns it and `compat-setup` sends it. */
export type CompatSetup =
  | { state: "idle" }
  | {
      state: "running";
      stage: CompatSetupStage;
      done: number;
      total: number;
      /** Bytes a second, for downloads. */
      rate: number | null;
      /** The connection is lost. Setup tries again by itself. */
      offline: boolean;
    }
  | { state: "failed"; failure: CompatFailure }
  | { state: "done" };

export interface CompatStatus {
  /** Apps can start now. */
  ready: boolean;
  /** This computer can run apps at all. */
  supported: boolean;
  /** Bytes that setup downloads. Null when it is not known (offline). */
  downloadBytes: number | null;
  /** Bytes of the browser that comes along for web pages. Null when one is here. */
  browserBytes: number | null;
  /** The address of its terms. */
  browserTerms: string | null;
  /** Bytes on the disk after setup. */
  installedBytes: number | null;
  freeBytes: number | null;
  /** Processor types whose apps can start. */
  abis: string[];
  /** Version of the program that runs the apps. */
  version: string | null;
  setup: CompatSetup;
}

export interface CompatLicence {
  id: string;
  text: string;
}

/** Sent with a `CompatSetup` payload. */
export const COMPAT_SETUP_EVENT = "compat-setup";
/** Sent with a `CompatApp` payload when an entry is new or has changed. */
export const COMPAT_APP_EVENT = "compat-app";
/** Sent with the id of an entry that was removed. */
export const COMPAT_REMOVED_EVENT = "compat-app-removed";
/** Sent with a `CompatReport` payload when something failed that no command started. */
export const COMPAT_PROBLEM_EVENT = "compat-problem";

/** A failure outside of a command, such as a file dropped on the window of an app. */
export interface CompatReport {
  /** The app in the library, or null for a file that was not added. */
  appId: string | null;
  name: string;
  failure: CompatFailure;
}

/** The commands, with their arguments and answers. Each rejects with a `CompatFailure`. */
export interface CompatCommands {
  compat_status: { args: undefined; answer: CompatStatus };
  compat_licence: { args: undefined; answer: CompatLicence };
  /** Get what is missing. Returns at once, `compat-setup` tells the rest. */
  compat_setup: {
    args: { acceptLicence: boolean; abi: string | null };
    answer: null;
  };
  compat_cancel_setup: { args: undefined; answer: null };
  compat_apps: { args: undefined; answer: CompatApp[] };
  /** Group the files of one drop by app. Call `compat_add` for each list. */
  compat_plan: { args: { paths: string[] }; answer: CompatPlan };
  /**
   * Add an APK, its splits, or an archive with split APKs to a phone. The files
   * are copied. Without a `phoneId` it goes to the phone that was used last. A
   * phone has an app once, so there the files update it. All phones have the
   * same version of an app.
   * With `setUp`, a person added it where the license line shows: what the app
   * needs downloads at once, and its first start is prepared.
   */
  compat_add: {
    args: { paths: string[]; setUp: boolean; phoneId: string | null };
    answer: CompatAdded;
  };
  /** Start an app, or bring the window of a running one to the front. */
  compat_open: { args: { id: string }; answer: null };
  compat_close: { args: { id: string }; answer: null };
  /** Remove an entry and its data. */
  compat_remove: { args: { id: string }; answer: null };
  /**
   * Put an app on another phone too, without its data. Without a `phoneId`, a
   * new phone of the same model gets it. Answers the app on that phone, also
   * when it was there already.
   */
  compat_duplicate: {
    args: { id: string; phoneId: string | null };
    answer: CompatApp;
  };
  compat_rename: { args: { id: string; name: string }; answer: CompatApp };
  compat_set_options: {
    args: { id: string; options: CompatOptions };
    answer: CompatApp;
  };
  /** Save a picture of a running app to the captures folder. Answers its path. */
  compat_screenshot: { args: { id: string }; answer: string };
}
