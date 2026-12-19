"use client";

import { useEffect } from "react";
import { I18nextProvider } from "react-i18next";

import i18n, { getLanguageWithFallback, SUPPORTED_LANGUAGES } from "@/i18n";

interface I18nProviderProps {
  children: React.ReactNode;
}

/**
 * Renders its children IMMEDIATELY.
 *
 * The previous version returned `null` until an effect fired, so the static
 * export's pre-rendered HTML inside the providers was empty and a single
 * hydration hiccup left the whole app permanently blank. i18next is
 * initialised synchronously at import with `lng: "en"` and `fallbackLng: "en"`,
 * so there is nothing to wait for: the first frame already has real strings,
 * and the locale switch below only ever swaps them for a better match.
 */
export function I18nProvider({ children }: I18nProviderProps) {
  useEffect(() => {
    const system = typeof navigator !== "undefined" ? navigator.language : "en";
    const language = getLanguageWithFallback(system);
    if (
      language !== i18n.language &&
      SUPPORTED_LANGUAGES.some((entry) => entry.code === language)
    ) {
      void i18n.changeLanguage(language);
    }
  }, []);

  return <I18nextProvider i18n={i18n}>{children}</I18nextProvider>;
}
