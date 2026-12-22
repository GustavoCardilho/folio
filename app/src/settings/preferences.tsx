import {
  createContext,
  useCallback,
  useContext,
  useEffect,
  useMemo,
  useState,
  type ReactNode,
} from "react";

import type { AgentId } from "@/folio/agent-api";
import {
  DEFAULT_PANEL_SIZES,
  sanitizePanelSizes,
  type PanelSizes,
} from "@/panel/layout";

/**
 * UI-only preferences, kept in localStorage. Anything the CLI must also read
 * (vault, folder) stays in the shared config file through `api.ts`.
 */
export type ThemePreference = "system" | "light" | "dark";

export interface Preferences {
  theme: ThemePreference;
  soundsEnabled: boolean;
  /** 0..1, applied to every sound. */
  soundVolume: number;
  /** When on, finished notes offer "Abrir no Obsidian". */
  obsidianEnabled: boolean;
  /** Persisted side-panel width percentages (`document`, `chat`). */
  panelSizes: PanelSizes;
  /** Remembered AI agent choice for Folio chat. */
  preferredAgent: AgentId | null;
}

export const DEFAULT_PREFERENCES: Preferences = {
  theme: "system",
  soundsEnabled: true,
  soundVolume: 0.6,
  obsidianEnabled: true,
  panelSizes: DEFAULT_PANEL_SIZES,
  preferredAgent: null,
};

const STORAGE_KEY = "folio.preferences.v1";

export function loadPreferences(): Preferences {
  try {
    const raw = localStorage.getItem(STORAGE_KEY);
    if (!raw) return DEFAULT_PREFERENCES;
    const parsed = JSON.parse(raw) as Partial<Preferences>;
    return {
      ...DEFAULT_PREFERENCES,
      ...parsed,
      panelSizes: sanitizePanelSizes(parsed.panelSizes),
    };
  } catch {
    return DEFAULT_PREFERENCES;
  }
}

interface PreferencesContextValue {
  preferences: Preferences;
  setPreference: <K extends keyof Preferences>(key: K, value: Preferences[K]) => void;
  /** The theme actually shown, after resolving "system". */
  resolvedTheme: "light" | "dark";
}

const PreferencesContext = createContext<PreferencesContextValue | null>(null);

function systemPrefersDark(): boolean {
  return window.matchMedia("(prefers-color-scheme: dark)").matches;
}

export function PreferencesProvider({ children }: { children: ReactNode }) {
  const [preferences, setPreferences] = useState<Preferences>(loadPreferences);
  const [systemDark, setSystemDark] = useState(systemPrefersDark);

  useEffect(() => {
    const media = window.matchMedia("(prefers-color-scheme: dark)");
    const onChange = () => setSystemDark(media.matches);
    media.addEventListener("change", onChange);
    return () => media.removeEventListener("change", onChange);
  }, []);

  const resolvedTheme: "light" | "dark" =
    preferences.theme === "system" ? (systemDark ? "dark" : "light") : preferences.theme;

  useEffect(() => {
    document.documentElement.classList.toggle("dark", resolvedTheme === "dark");
  }, [resolvedTheme]);

  const setPreference = useCallback(
    <K extends keyof Preferences>(key: K, value: Preferences[K]) => {
      setPreferences((prev) => {
        const next = { ...prev, [key]: value };
        localStorage.setItem(STORAGE_KEY, JSON.stringify(next));
        return next;
      });
    },
    [],
  );

  const value = useMemo(
    () => ({ preferences, setPreference, resolvedTheme }),
    [preferences, setPreference, resolvedTheme],
  );

  return <PreferencesContext.Provider value={value}>{children}</PreferencesContext.Provider>;
}

export function usePreferences(): PreferencesContextValue {
  const ctx = useContext(PreferencesContext);
  if (!ctx) throw new Error("usePreferences must be used inside PreferencesProvider");
  return ctx;
}
