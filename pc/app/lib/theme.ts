"use client";

import { useCallback, useEffect, useState } from "react";

export type ThemeChoice = "system" | "dark" | "light";

export const THEME_KEY = "uberdisplay.theme";
const THEME_EVENT = "uberdisplay:theme";

const systemTheme = (): "dark" | "light" =>
  window.matchMedia("(prefers-color-scheme: light)").matches ? "light" : "dark";

const readChoice = (): ThemeChoice => {
  try {
    const saved = window.localStorage.getItem(THEME_KEY);
    return saved === "dark" || saved === "light" ? saved : "system";
  } catch (_error) {
    return "system";
  }
};

const apply = (choice: ThemeChoice) => {
  document.documentElement.dataset.theme = choice === "system" ? systemTheme() : choice;
};

/**
 * Runs in <head> before first paint so the window never flashes the wrong theme.
 * Keep in step with `apply` above.
 */
export const themeInitScript = `(function(){try{var c=localStorage.getItem("${THEME_KEY}");var t=c==="dark"||c==="light"?c:(matchMedia("(prefers-color-scheme: light)").matches?"light":"dark");document.documentElement.dataset.theme=t;}catch(e){document.documentElement.dataset.theme="dark";}})();`;

/** System / Dark / Light, saved on this PC and shared by every view in the window. */
export function useTheme(): [ThemeChoice, (choice: ThemeChoice) => void] {
  const [choice, setChoiceState] = useState<ThemeChoice>("system");

  useEffect(() => {
    setChoiceState(readChoice());
    const onChange = () => setChoiceState(readChoice());
    const media = window.matchMedia("(prefers-color-scheme: light)");
    const onSystem = () => apply(readChoice());
    window.addEventListener(THEME_EVENT, onChange);
    window.addEventListener("storage", onChange);
    media.addEventListener("change", onSystem);
    return () => {
      window.removeEventListener(THEME_EVENT, onChange);
      window.removeEventListener("storage", onChange);
      media.removeEventListener("change", onSystem);
    };
  }, []);

  const setChoice = useCallback((next: ThemeChoice) => {
    try {
      if (next === "system") {
        window.localStorage.removeItem(THEME_KEY);
      } else {
        window.localStorage.setItem(THEME_KEY, next);
      }
    } catch (_error) {
      // Not saved; still applied for this window.
    }
    apply(next);
    setChoiceState(next);
    window.dispatchEvent(new Event(THEME_EVENT));
  }, []);

  return [choice, setChoice];
}
