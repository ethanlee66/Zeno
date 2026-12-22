export type DesktopTheme = "light" | "dark" | "system";

export interface TitleBarOverlayVisuals {
  color: string;
  symbolColor: string;
  height: number;
}

export interface WindowThemeVisuals {
  backgroundColor: string;
  titleBarOverlay: TitleBarOverlayVisuals;
}

export const TITLE_BAR_OVERLAY_HEIGHT = 44;

const VALID_THEMES = new Set<DesktopTheme>(["light", "dark", "system"]);

export function parseDesktopTheme(raw: unknown): DesktopTheme | null {
  if (typeof raw !== "string") return null;
  const trimmed = raw.trim();
  return VALID_THEMES.has(trimmed as DesktopTheme) ? (trimmed as DesktopTheme) : null;
}

/**
 * Window background and Windows Window Controls Overlay colors for the active dark/light state.
 * Uses a transparent overlay so the native caption buttons blend with the rounded app shell and
 * modal backdrops instead of painting a solid box in the corner; RGB matches the theme polarity
 * so Windows hover highlights keep readable contrast.
 */
export function resolveWindowThemeVisuals(isDark: boolean): WindowThemeVisuals {
  return isDark
    ? {
        backgroundColor: "#0f1014",
        titleBarOverlay: {
          color: "rgba(0, 0, 0, 0)",
          symbolColor: "#c1c5d4",
          height: TITLE_BAR_OVERLAY_HEIGHT,
        },
      }
    : {
        backgroundColor: "#f2f2f5",
        titleBarOverlay: {
          color: "rgba(255, 255, 255, 0)",
          symbolColor: "#52525b",
          height: TITLE_BAR_OVERLAY_HEIGHT,
        },
      };
}
