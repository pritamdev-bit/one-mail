// Phase 8: theme selection. Themes swap only the color tokens defined in
// App.css (`data-theme` on <html>); layout and type never change.

export type ThemeId = "dark" | "monochrome" | "light";

export const THEMES: { id: ThemeId; label: string; description: string }[] = [
  {
    id: "dark",
    label: "Dark",
    description:
      "The default: warm cream on near-black with the orange accent.",
  },
  {
    id: "monochrome",
    label: "Monochrome",
    description:
      "Grayscale, high contrast. No color; states rely on weight and tone.",
  },
  {
    id: "light",
    label: "Light",
    description:
      "Cream and white surfaces with dark text; the orange accent stays.",
  },
];

const THEME_KEY = "one-mail-theme";

/** The persisted theme, or Dark (the primary theme) on first launch. */
export function loadTheme(): ThemeId {
  try {
    const v = localStorage.getItem(THEME_KEY);
    if (v === "dark" || v === "monochrome" || v === "light") return v;
  } catch {
    // Storage can be unavailable; fall through to the default.
  }
  return "dark";
}

/** Apply a theme to the document and persist the choice. */
export function applyTheme(id: ThemeId): void {
  document.documentElement.dataset.theme = id;
  try {
    localStorage.setItem(THEME_KEY, id);
  } catch {
    // Persistence is a nicety; the theme still applies this session.
  }
}
