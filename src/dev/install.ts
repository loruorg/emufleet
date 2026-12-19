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
  console.info(`[dev] mock backend, scene ${scene}`);
}
