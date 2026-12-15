import i18n from "i18next";
import { initReactI18next } from "react-i18next";
import en from "./locales/en.json";
import ko from "./locales/ko.json";
import zhTW from "./locales/zh-TW.json";

const savedLangRaw = localStorage.getItem("valoutils-lang") ?? "en";
const savedLang = savedLangRaw === "kr" ? "ko" : savedLangRaw;

i18n.use(initReactI18next).init({
  resources: {
    en: { translation: en },
    ko: { translation: ko },
    "zh-TW": { translation: zhTW },
  },
  lng: savedLang,
  fallbackLng: "en",
  interpolation: { escapeValue: false },
});

/**
 * The language also goes to config.json (`appLanguage`) so the backend can
 * follow it: the phone Remote chat page is served by the Rust side.
 */
const shareLanguage = (lng: string) => {
  if (typeof window === "undefined" || !("__TAURI_INTERNALS__" in window)) return;
  import("@tauri-apps/api/core")
    .then(({ invoke }) => invoke("config_set", { args: ["appLanguage", lng] }))
    .catch(() => {
      /* Only the phone page follows it; the app itself doesn't need this. */
    });
};
shareLanguage(i18n.language);
i18n.on("languageChanged", shareLanguage);

export default i18n;
