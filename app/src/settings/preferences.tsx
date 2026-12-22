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
import type {
  NumberPosition,
  StampLayer,
  Turn,
  WatermarkPosition,
} from "@/tools/pdf-tool/types";

/**
 * UI-only preferences, kept in localStorage. Anything the CLI must also read
 * (vault, folder) stays in the shared config file through `api.ts`.
 * Never store file paths or passwords here.
 */
export type ThemePreference = "system" | "light" | "dark";

export interface RotateToolPrefs {
  scope: "all" | "selected";
  turn: Turn;
}

export interface WatermarkToolPrefs {
  contentKind: "text" | "image";
  text: string;
  opacity: number;
  angle: number;
  size: number;
  color: string;
  position: WatermarkPosition;
  layer: StampLayer;
}

export interface NumberPagesToolPrefs {
  position: NumberPosition;
  template: string;
  startNumber: number;
  skipCover: boolean;
  size: number;
  margin: number;
  color: string;
}

export interface ToolOptionsPreferences {
  rotate: RotateToolPrefs;
  watermark: WatermarkToolPrefs;
  numberPages: NumberPagesToolPrefs;
}

export const DEFAULT_TOOL_OPTIONS: ToolOptionsPreferences = {
  rotate: {
    scope: "all",
    turn: "right",
  },
  watermark: {
    contentKind: "text",
    text: "CONFIDENCIAL",
    opacity: 0.25,
    angle: 45,
    size: 48,
    color: "#666666",
    position: "center",
    layer: "over",
  },
  numberPages: {
    position: "bottomCenter",
    template: "{n} de {total}",
    startNumber: 1,
    skipCover: false,
    size: 10,
    margin: 24,
    color: "#4a4640",
  },
};

const VALID_TURNS: ReadonlySet<string> = new Set<Turn>(["right", "half", "left"]);
const VALID_WM_POSITIONS: ReadonlySet<string> = new Set<WatermarkPosition>([
  "topLeft",
  "topCenter",
  "topRight",
  "middleLeft",
  "center",
  "middleRight",
  "bottomLeft",
  "bottomCenter",
  "bottomRight",
  "tiled",
]);
const VALID_NUM_POSITIONS: ReadonlySet<string> = new Set<NumberPosition>([
  "topLeft",
  "topCenter",
  "topRight",
  "bottomLeft",
  "bottomCenter",
  "bottomRight",
]);
const HEX_COLOR_RE = /^#[0-9a-fA-F]{6}$/;

function clampNum(val: unknown, min: number, max: number, fallback: number): number {
  if (typeof val !== "number" || !Number.isFinite(val)) return fallback;
  return Math.max(min, Math.min(max, val));
}

/** Sanitize persisted per-tool options; strips unknown fields (never keeps paths or passwords). */
export function sanitizeToolOptions(raw: unknown): ToolOptionsPreferences {
  const obj = raw && typeof raw === "object" ? (raw as Record<string, unknown>) : {};
  const r = obj.rotate && typeof obj.rotate === "object" ? (obj.rotate as Record<string, unknown>) : {};
  const w = obj.watermark && typeof obj.watermark === "object" ? (obj.watermark as Record<string, unknown>) : {};
  const n = obj.numberPages && typeof obj.numberPages === "object" ? (obj.numberPages as Record<string, unknown>) : {};

  return {
    rotate: {
      scope: r.scope === "selected" ? "selected" : "all",
      turn: typeof r.turn === "string" && VALID_TURNS.has(r.turn) ? (r.turn as Turn) : DEFAULT_TOOL_OPTIONS.rotate.turn,
    },
    watermark: {
      contentKind: w.contentKind === "image" ? "image" : "text",
      text:
        typeof w.text === "string"
          ? w.text.slice(0, 200)
          : DEFAULT_TOOL_OPTIONS.watermark.text,
      opacity: clampNum(w.opacity, 0.05, 1, DEFAULT_TOOL_OPTIONS.watermark.opacity),
      angle: clampNum(w.angle, -180, 180, DEFAULT_TOOL_OPTIONS.watermark.angle),
      size: clampNum(w.size, 8, 500, DEFAULT_TOOL_OPTIONS.watermark.size),
      color:
        typeof w.color === "string" && HEX_COLOR_RE.test(w.color)
          ? w.color
          : DEFAULT_TOOL_OPTIONS.watermark.color,
      position:
        typeof w.position === "string" && VALID_WM_POSITIONS.has(w.position)
          ? (w.position as WatermarkPosition)
          : DEFAULT_TOOL_OPTIONS.watermark.position,
      layer: w.layer === "under" ? "under" : "over",
    },
    numberPages: {
      position:
        typeof n.position === "string" && VALID_NUM_POSITIONS.has(n.position)
          ? (n.position as NumberPosition)
          : DEFAULT_TOOL_OPTIONS.numberPages.position,
      template:
        typeof n.template === "string" && n.template.trim().length > 0
          ? n.template.slice(0, 120)
          : DEFAULT_TOOL_OPTIONS.numberPages.template,
      startNumber: Math.round(clampNum(n.startNumber, 0, 99999, DEFAULT_TOOL_OPTIONS.numberPages.startNumber)),
      skipCover: typeof n.skipCover === "boolean" ? n.skipCover : DEFAULT_TOOL_OPTIONS.numberPages.skipCover,
      size: clampNum(n.size, 6, 72, DEFAULT_TOOL_OPTIONS.numberPages.size),
      margin: clampNum(n.margin, 4, 200, DEFAULT_TOOL_OPTIONS.numberPages.margin),
      color:
        typeof n.color === "string" && HEX_COLOR_RE.test(n.color)
          ? n.color
          : DEFAULT_TOOL_OPTIONS.numberPages.color,
    },
  };
}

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
  /** Last-used options per editing tool (never file paths or passwords). */
  toolOptions: ToolOptionsPreferences;
}

export const DEFAULT_PREFERENCES: Preferences = {
  theme: "system",
  soundsEnabled: true,
  soundVolume: 0.6,
  obsidianEnabled: true,
  panelSizes: DEFAULT_PANEL_SIZES,
  preferredAgent: null,
  toolOptions: DEFAULT_TOOL_OPTIONS,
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
      toolOptions: sanitizeToolOptions(parsed.toolOptions),
    };
  } catch {
    return DEFAULT_PREFERENCES;
  }
}

interface PreferencesContextValue {
  preferences: Preferences;
  setPreference: <K extends keyof Preferences>(key: K, value: Preferences[K]) => void;
  setToolOption: <K extends keyof ToolOptionsPreferences>(
    tool: K,
    patch: Partial<ToolOptionsPreferences[K]>,
  ) => void;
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

  const setToolOption = useCallback(
    <K extends keyof ToolOptionsPreferences>(
      tool: K,
      patch: Partial<ToolOptionsPreferences[K]>,
    ) => {
      setPreferences((prev) => {
        const merged = {
          ...prev.toolOptions,
          [tool]: { ...prev.toolOptions[tool], ...patch },
        };
        const next = { ...prev, toolOptions: sanitizeToolOptions(merged) };
        localStorage.setItem(STORAGE_KEY, JSON.stringify(next));
        return next;
      });
    },
    [],
  );

  const value = useMemo(
    () => ({ preferences, setPreference, setToolOption, resolvedTheme }),
    [preferences, setPreference, setToolOption, resolvedTheme],
  );

  return <PreferencesContext.Provider value={value}>{children}</PreferencesContext.Provider>;
}

export function usePreferences(): PreferencesContextValue {
  const ctx = useContext(PreferencesContext);
  if (!ctx) throw new Error("usePreferences must be used inside PreferencesProvider");
  return ctx;
}
