import {
  createContext,
  useCallback,
  useContext,
  useEffect,
  useMemo,
  useRef,
  useState,
  type ReactNode,
} from "react";

import { getConfig, saveConfig } from "@/api";
import { useFolio } from "@/folio/folio";
import { DEFAULT_FOLDER } from "@/state";
import type { AppConfig } from "@/types";

/**
 * The config shared with the CLI (`~/.config/folio/config.toml`).
 * `vault` is the output root: any folder works; it only needs to be an
 * Obsidian vault for "Abrir no Obsidian". Notes land in `<vault>/<folder>/`.
 */
interface ConfigValue {
  config: AppConfig;
  loading: boolean;
  /** Persist a new config. Resolves to the saved value; reports errors via Folio. */
  update: (next: AppConfig) => Promise<AppConfig | null>;
}

const ConfigContext = createContext<ConfigValue | null>(null);

function formatError(err: unknown): string {
  if (typeof err === "string") return err;
  if (err instanceof Error) return err.message;
  return String(err);
}

export function ConfigProvider({ children }: { children: ReactNode }) {
  const { say } = useFolio();
  const [config, setConfig] = useState<AppConfig>({ vault: null, folder: DEFAULT_FOLDER });
  const [loading, setLoading] = useState(true);

  // StrictMode runs effects twice in dev; load once so an error is said once.
  const started = useRef(false);
  useEffect(() => {
    if (started.current) return;
    started.current = true;
    getConfig()
      .then(setConfig)
      .catch((err) =>
        say({ tone: "error", text: "Não consegui ler suas configurações.", detail: formatError(err) }),
      )
      .finally(() => setLoading(false));
  }, [say]);

  const update = useCallback(
    async (next: AppConfig) => {
      const normalized = { ...next, folder: next.folder.trim() || DEFAULT_FOLDER };
      try {
        const saved = await saveConfig(normalized);
        setConfig(saved);
        return saved;
      } catch (err) {
        say({ tone: "error", text: "Não consegui salvar essa configuração.", detail: formatError(err) });
        return null;
      }
    },
    [say],
  );

  const value = useMemo(() => ({ config, loading, update }), [config, loading, update]);
  return <ConfigContext.Provider value={value}>{children}</ConfigContext.Provider>;
}

export function useConfig(): ConfigValue {
  const ctx = useContext(ConfigContext);
  if (!ctx) throw new Error("useConfig must be used inside ConfigProvider");
  return ctx;
}
