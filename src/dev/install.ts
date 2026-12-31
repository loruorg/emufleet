/**
 * Dev harness entry. Loaded only by `next dev` when no Tauri runtime is
 * present: it installs a fake IPC so every screen renders in a browser.
 */

import { mockIPC, mockWindows } from "@tauri-apps/api/mocks";

import { createBackend, type Scene } from "@/dev/backend";

export function install(): void {
  const params = new URLSearchParams(window.location.search);
  const scene = (params.get("scene") ?? "fleet") as Scene;
  const path = window.location.pathname;
  mockWindows(
    path.startsWith("/device")
      ? `device-${params.get("device") ?? "checkout"}`
      : path.startsWith("/fleet")
        ? "fleet"
        : "main",
  );
  const backend = createBackend(scene, params);
  mockIPC((cmd, args) => backend.invoke(cmd, args as never), {
    shouldMockEvents: true,
  });
  keepEventTargets();
  console.info(`[dev] mock backend, scene ${scene}`);
}

interface Internals {
  invoke: (cmd: string, args?: unknown, options?: unknown) => Promise<unknown>;
  metadata: { currentWebview: { label: string } };
}

/**
 * The mocked events reach every listener. In the app a listener with a target
 * hears only the events of that window, so a listener for another window is
 * not registered here.
 */
function keepEventTargets(): void {
  const internals = (window as unknown as { __TAURI_INTERNALS__: Internals })
    .__TAURI_INTERNALS__;
  const { invoke } = internals;
  const own = internals.metadata.currentWebview.label;
  internals.invoke = (cmd, args, options) => {
    if (cmd === "plugin:event|listen") {
      const target = (args as { target?: { label?: string } }).target?.label;
      if (target && target !== own) return Promise.resolve(-1);
    }
    return invoke(cmd, args, options);
  };
}
