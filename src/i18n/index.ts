import i18n from "i18next";
import { initReactI18next } from "react-i18next";

// Convention: UI strings are namespaced by feature area, one file per area under
// `locales/<lang>/`. A new feature adds its OWN `locales/en/<area>.json` and
// registers it in the `enResources` list below — never edit a shared JSON blob,
// so parallel work on different features cannot collide in the same file.
// The files are deep-merged into a single flat `translation` namespace, so every
// `t("area.key")` call keeps resolving exactly as it did from the old en.json.
import enCommon from "./locales/en/common.json";
import enCompat from "./locales/en/compat.json";
import enConnect from "./locales/en/connect.json";
import enEggs from "./locales/en/eggs.json";
import enFolder from "./locales/en/folder.json";
import enIntegrations from "./locales/en/integrations.json";
import enMotion from "./locales/en/motion.json";
import enOnboarding from "./locales/en/onboarding.json";
import enPhone from "./locales/en/phone.json";
import enPhones from "./locales/en/phones.json";
import enRoutes from "./locales/en/routes.json";
import enSettings from "./locales/en/settings.json";
import enShell from "./locales/en/shell.json";
import enUpdater from "./locales/en/updater.json";

export const SUPPORTED_LANGUAGES = [
  { code: "en", name: "English", nativeName: "English" },
] as const;

export function getLanguageWithFallback(systemLocale: string): string {
  const baseLanguage = systemLocale.split(/[-_]/)[0].toLowerCase();

  if (SUPPORTED_LANGUAGES.some((lang) => lang.code === baseLanguage)) {
    return baseLanguage;
  }

  return "en";
}

type TranslationTree = { [key: string]: string | TranslationTree };

function isTranslationTree(value: unknown): value is TranslationTree {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

/**
 * Merge locale files into one resource tree. Nested objects merge recursively;
 * a duplicated leaf key across two files is a bug, so it throws instead of
 * letting the later file silently win.
 */
function mergeTranslations(parts: readonly TranslationTree[]): TranslationTree {
  const merge = (
    target: TranslationTree,
    source: TranslationTree,
    path: readonly string[],
  ): TranslationTree => {
    for (const [key, value] of Object.entries(source)) {
      if (key === "__proto__" || key === "constructor" || key === "prototype") {
        throw new Error(
          `Reserved translation key: ${[...path, key].join(".")}`,
        );
      }
      const existing = target[key];
      if (isTranslationTree(existing) && isTranslationTree(value)) {
        merge(existing, value, [...path, key]);
      } else if (existing !== undefined) {
        throw new Error(
          `Duplicate translation key: ${[...path, key].join(".")}`,
        );
      } else {
        target[key] = isTranslationTree(value)
          ? merge({}, value, [...path, key])
          : value;
      }
    }
    return target;
  };

  return parts.reduce<TranslationTree>((acc, part) => merge(acc, part, []), {});
}

// Register every `locales/en/*.json` file here.
const enResources = [
  enCommon,
  enCompat,
  enConnect,
  enEggs,
  enFolder,
  enIntegrations,
  enMotion,
  enOnboarding,
  enPhone,
  enPhones,
  enRoutes,
  enSettings,
  enShell,
  enUpdater,
] as const;

const resources = {
  en: { translation: mergeTranslations(enResources) },
};

i18n.use(initReactI18next).init({
  resources,
  lng: "en",
  fallbackLng: "en",
  interpolation: {
    escapeValue: false,
  },
  react: {
    useSuspense: false,
  },
});

export default i18n;
