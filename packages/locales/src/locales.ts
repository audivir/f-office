/**
 * The 18 BCP-47 languages of F-Office. English has no URL prefix and is the `x-default`
 * of every `hreflang` cluster. Every other language lives under its prefix.
 */

export const LOCALE_CODES = [
  "en",
  "es",
  "pt",
  "de",
  "fr",
  "it",
  "ja",
  "zh-Hans",
  "zh-Hant",
  "ko",
  "tr",
  "ru",
  "id",
  "vi",
  "pl",
  "nl",
  "th",
  "ar",
] as const;

export type LocaleCode = (typeof LOCALE_CODES)[number];

/** Locales currently shipped with translated catalogs in `@f-office/locales/<lang>`. */
export const AVAILABLE_LOCALES = ["en", "zh-Hans", "ja", "ar"] as const;

export type AvailableLocaleCode = (typeof AVAILABLE_LOCALES)[number];

/** The scripts that load a subset UI font of their own; Latin and Cyrillic use the system's. */
export type UiFont = "sc" | "tc" | "jp" | "kr" | "thai" | "arabic";

export type Locale = {
  /** The BCP 47 tag of `<html lang>`, `hreflang`, and `Intl`. */
  readonly code: LocaleCode;
  /** The URL path prefix for localized landing pages, empty for English. */
  readonly prefix: string;
  /** The language's name in its own script, for the language switcher. */
  readonly endonym: string;
  readonly dir: "ltr" | "rtl";
  /** The Open Graph locale. */
  readonly og: string;
  readonly uiFont: UiFont | null;
};

export const LOCALES: readonly Locale[] = [
  {
    code: "en",
    prefix: "",
    endonym: "English",
    dir: "ltr",
    og: "en_US",
    uiFont: null,
  },
  {
    code: "es",
    prefix: "es",
    endonym: "Español",
    dir: "ltr",
    og: "es_ES",
    uiFont: null,
  },
  {
    code: "pt",
    prefix: "pt",
    endonym: "Português",
    dir: "ltr",
    og: "pt_BR",
    uiFont: null,
  },
  {
    code: "de",
    prefix: "de",
    endonym: "Deutsch",
    dir: "ltr",
    og: "de_DE",
    uiFont: null,
  },
  {
    code: "fr",
    prefix: "fr",
    endonym: "Français",
    dir: "ltr",
    og: "fr_FR",
    uiFont: null,
  },
  {
    code: "it",
    prefix: "it",
    endonym: "Italiano",
    dir: "ltr",
    og: "it_IT",
    uiFont: null,
  },
  {
    code: "ja",
    prefix: "ja",
    endonym: "日本語",
    dir: "ltr",
    og: "ja_JP",
    uiFont: "jp",
  },
  {
    code: "zh-Hans",
    prefix: "zh",
    endonym: "简体中文",
    dir: "ltr",
    og: "zh_CN",
    uiFont: "sc",
  },
  {
    code: "zh-Hant",
    prefix: "zh-tw",
    endonym: "繁體中文",
    dir: "ltr",
    og: "zh_TW",
    uiFont: "tc",
  },
  {
    code: "ko",
    prefix: "ko",
    endonym: "한국어",
    dir: "ltr",
    og: "ko_KR",
    uiFont: "kr",
  },
  {
    code: "tr",
    prefix: "tr",
    endonym: "Türkçe",
    dir: "ltr",
    og: "tr_TR",
    uiFont: null,
  },
  {
    code: "ru",
    prefix: "ru",
    endonym: "Русский",
    dir: "ltr",
    og: "ru_RU",
    uiFont: null,
  },
  {
    code: "id",
    prefix: "id",
    endonym: "Bahasa Indonesia",
    dir: "ltr",
    og: "id_ID",
    uiFont: null,
  },
  {
    code: "vi",
    prefix: "vi",
    endonym: "Tiếng Việt",
    dir: "ltr",
    og: "vi_VN",
    uiFont: null,
  },
  {
    code: "pl",
    prefix: "pl",
    endonym: "Polski",
    dir: "ltr",
    og: "pl_PL",
    uiFont: null,
  },
  {
    code: "nl",
    prefix: "nl",
    endonym: "Nederlands",
    dir: "ltr",
    og: "nl_NL",
    uiFont: null,
  },
  {
    code: "th",
    prefix: "th",
    endonym: "ไทย",
    dir: "ltr",
    og: "th_TH",
    uiFont: "thai",
  },
  {
    code: "ar",
    prefix: "ar",
    endonym: "العربية",
    dir: "rtl",
    og: "ar_AR",
    uiFont: "arabic",
  },
];

/** Returns the locale metadata for `code`. */
export function localeOf(code: LocaleCode): Locale {
  const found = LOCALES.find((locale) => locale.code === code);
  if (!found) {
    throw new Error(`Unknown locale ${code}`);
  }
  return found;
}

/** Returns whether `value` is a supported {@link LocaleCode}. */
export function isLocaleCode(value: unknown): value is LocaleCode {
  return (LOCALE_CODES as readonly unknown[]).includes(value);
}

/** Returns whether `value` is one of the currently shipped {@link AVAILABLE_LOCALES}. */
export function isAvailableLocale(value: unknown): value is AvailableLocaleCode {
  return (AVAILABLE_LOCALES as readonly unknown[]).includes(value);
}

/** The Chinese regions and script subtags that read Traditional characters. */
const TRADITIONAL = new Set(["tw", "hk", "mo", "hant"]);

/**
 * Matches a BCP-47 browser language tag such as `pt-BR`, `zh-HK`, or `es-419` to the best
 * supported {@link LocaleCode}, or `null` when none matches.
 */
export function matchLanguage(tag: string): LocaleCode | null {
  const parts = tag.trim().toLowerCase().split(/[-_]/);
  const primary = parts[0] ?? "";
  if (primary === "zh") {
    return parts.slice(1).some((part) => TRADITIONAL.has(part))
      ? "zh-Hant"
      : "zh-Hans";
  }
  if (primary === "in") {
    return "id";
  }
  const found = LOCALES.find((locale) => locale.code === primary);
  return found ? found.code : null;
}

/**
 * Returns the first language in `languages` (e.g. `navigator.languages`) that matches a
 * supported {@link LocaleCode}, or `null`.
 */
export function preferredLocale(
  languages: readonly string[],
): LocaleCode | null {
  for (const tag of languages) {
    const match = matchLanguage(tag);
    if (match) {
      return match;
    }
  }
  return null;
}

/** Returns text direction (`"ltr"` or `"rtl"`) for any BCP-47 locale tag. */
export function localeDirection(locale: string | undefined): "ltr" | "rtl" {
  if (!locale) return "ltr";
  const matched = matchLanguage(locale);
  if (matched) return localeOf(matched).dir;
  const primary = locale.trim().toLowerCase().split(/[-_]/)[0] ?? "";
  return primary === "ar" || primary === "he" || primary === "fa" || primary === "ur"
    ? "rtl"
    : "ltr";
}
