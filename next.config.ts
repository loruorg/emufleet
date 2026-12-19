import type { NextConfig } from "next";
import { PHASE_DEVELOPMENT_SERVER } from "next/constants";

// The production export goes to `dist`, which `tauri::generate_context!`
// embeds. The dev server writes its caches to `.next` instead, so a running
// `next dev` never puts hundreds of megabytes of cache into a Rust build.
export default function config(phase: string): NextConfig {
  return {
    reactStrictMode: true,
    output: "export",
    images: {
      unoptimized: true,
    },
    distDir: phase === PHASE_DEVELOPMENT_SERVER ? ".next" : "dist",
    compiler: {
      // `console.info` is kept for the one startup banner in the console.
      removeConsole:
        process.env.NODE_ENV === "production" ? { exclude: ["info"] } : false,
    },
  };
}
