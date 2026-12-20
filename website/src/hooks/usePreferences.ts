import { useEffect, useState } from "react";

export type Locale = "zh-CN" | "en";
export type ThemeMode = "light" | "dark";

const LOCALE_KEY = "zeno-site-locale";
const THEME_KEY = "zeno-site-theme";

function detectInitialLocale(): Locale {
  if (typeof window === "undefined") return "zh-CN";
  const saved = window.localStorage.getItem(LOCALE_KEY);
  if (saved === "zh-CN" || saved === "en") return saved;
  return navigator.language.toLowerCase().startsWith("zh") ? "zh-CN" : "zh-CN";
}

function detectInitialTheme(): ThemeMode {
  if (typeof window === "undefined") return "light";
  const saved = window.localStorage.getItem(THEME_KEY);
  if (saved === "light" || saved === "dark") return saved;
  return "light";
}

export function usePreferences() {
  const [locale, setLocale] = useState<Locale>(detectInitialLocale);
  const [theme, setTheme] = useState<ThemeMode>(detectInitialTheme);

  useEffect(() => {
    document.documentElement.setAttribute("data-theme", theme);
    window.localStorage.setItem(THEME_KEY, theme);
  }, [theme]);

  useEffect(() => {
    document.documentElement.setAttribute("lang", locale);
    window.localStorage.setItem(LOCALE_KEY, locale);
  }, [locale]);

  const toggleTheme = () => setTheme((prev) => (prev === "light" ? "dark" : "light"));
  const toggleLocale = () => setLocale((prev) => (prev === "zh-CN" ? "en" : "zh-CN"));

  return {
    locale,
    setLocale,
    toggleLocale,
    theme,
    setTheme,
    toggleTheme,
  };
}
