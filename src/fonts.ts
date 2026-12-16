// Font selection (Settings → Font). The chosen family is applied through
// `data-font` on <html>; App.css maps each id to the actual font stack.
// Stacks include platform fallbacks so the app still renders when the
// Google Fonts request is unavailable (offline first launch).

export type FontId = "plex" | "inter" | "ubuntu" | "system";

export const FONTS: {
  id: FontId;
  label: string;
  description: string;
  stack: string;
}[] = [
  {
    id: "plex",
    label: "IBM Plex Mono",
    description: "The current monospaced look: crisp and technical.",
    stack: '"IBM Plex Mono", ui-monospace, SFMono-Regular, Menlo, monospace',
  },
  {
    id: "inter",
    label: "Inter",
    description:
      "Neutral, compact UI sans used by Linear, Notion, and many modern apps.",
    stack:
      '"Inter", ui-sans-serif, system-ui, -apple-system, "Segoe UI", sans-serif',
  },
  {
    id: "ubuntu",
    label: "Ubuntu",
    description:
      "Ubuntu's humanist sans, used across the Ubuntu desktop and GNOME apps.",
    stack:
      '"Ubuntu", ui-sans-serif, system-ui, -apple-system, "Segoe UI", sans-serif',
  },
  {
    id: "system",
    label: "System",
    description:
      "Your operating system's default UI font: Segoe UI on Windows, San Francisco on macOS, Cantarell on Linux.",
    stack:
      'system-ui, -apple-system, "Segoe UI", Roboto, "Helvetica Neue", Arial, sans-serif',
  },
];

const FONT_KEY = "one-mail-font";

/** The persisted font, or IBM Plex Mono (the current design) by default. */
export function loadFont(): FontId {
  try {
    const v = localStorage.getItem(FONT_KEY);
    if (v === "plex" || v === "inter" || v === "ubuntu" || v === "system") {
      return v;
    }
  } catch {
    // Storage can be unavailable; fall through to the default.
  }
  return "plex";
}

/** Apply a font to the document and persist the choice. */
export function applyFont(id: FontId): void {
  document.documentElement.dataset.font = id;
  try {
    localStorage.setItem(FONT_KEY, id);
  } catch {
    // Persistence is a nicety; the font still applies this session.
  }
}
