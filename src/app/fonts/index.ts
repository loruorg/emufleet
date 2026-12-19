import localFont from "next/font/local";

/**
 * The two faces this product owns.
 *
 * **Technor** (Fontshare, self-hosted here as woff2) is the display voice:
 * a squared, engineered grotesque with sheared terminals. It carries the
 * wordmark, device names and section titles, and nothing else. It was picked
 * by rendering ten Fontshare candidates at real UI sizes against real EmuFleet
 * copy, not from memory, and it is deliberately off every default shelf.
 *
 * **Tabular** (Fontshare) is a true monospace — measured, every glyph is 0.6em
 * — used ONLY for genuine data: serials, ports, byte counts, ABIs, API levels,
 * timestamps and log lines. It is never the house voice.
 *
 * Everything else is `system-ui`, which is genuinely neutral rather than a
 * trend pick, and is declared as `--font-sans` in `globals.css`.
 *
 * Only the weights in use ship: Technor at 400 (titles are never bold), and
 * Tabular at 400 and 500 (data inside a medium-weight label).
 */
export const technor = localFont({
  variable: "--font-technor",
  display: "swap",
  adjustFontFallback: false,
  fallback: ["ui-sans-serif", "system-ui", "sans-serif"],
  src: [{ path: "./Technor-400.woff2", weight: "400", style: "normal" }],
});

export const tabular = localFont({
  variable: "--font-tabular",
  display: "swap",
  adjustFontFallback: false,
  fallback: ["ui-monospace", "SFMono-Regular", "Menlo", "monospace"],
  src: [
    { path: "./Tabular-400.woff2", weight: "400", style: "normal" },
    { path: "./Tabular-500.woff2", weight: "500", style: "normal" },
  ],
});
