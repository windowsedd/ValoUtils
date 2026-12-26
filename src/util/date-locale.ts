import i18n from "i18next";

/**
 * The locale dates are written in: the app's language, not the browser's, so a
 * Chinese page never says "Wed, Dec 23". English keeps the PC's own variant
 * (day or month first) when Windows is in English too.
 */
export const dateLocale = (language = i18n.language || "en", system = globalThis.navigator?.language ?? ""): string =>
  language.startsWith("en") ? (system.startsWith("en") ? system : "en") : language;
