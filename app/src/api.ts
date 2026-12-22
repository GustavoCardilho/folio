import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { getCurrentWebview } from "@tauri-apps/api/webview";
import { open } from "@tauri-apps/plugin-dialog";
import { strings } from "./i18n.ts";
import type {
  AppConfig,
  ConversionProgressEvent,
  ConvertBatchRequest,
  InputExpansion,
} from "./types.ts";

const PROGRESS_EVENT = "conversion-progress";

export async function getConfig(): Promise<AppConfig> {
  return invoke<AppConfig>("get_config");
}

export async function saveConfig(config: AppConfig): Promise<AppConfig> {
  return invoke<AppConfig>("save_config", { config });
}

export async function defaultDestination(): Promise<string | null> {
  return invoke<string | null>("default_destination");
}

export async function expandInputs(paths: string[]): Promise<InputExpansion> {
  return invoke<InputExpansion>("expand_inputs", { paths });
}

export async function convertFiles(request: ConvertBatchRequest): Promise<void> {
  return invoke<void>("convert_files", { request });
}

export async function cancelConversions(ids: string[] | null): Promise<number> {
  return invoke<number>("cancel_conversions", { ids });
}

export async function openInObsidian(notePath: string): Promise<void> {
  return invoke<void>("open_in_obsidian", { notePath });
}

export async function pickVaultFolder(
  defaultPath?: string | null,
): Promise<string | null> {
  const selected = await open({
    directory: true,
    multiple: false,
    title: strings.dialogs.pickVaultTitle,
    defaultPath: defaultPath ?? undefined,
  });
  return typeof selected === "string" ? selected : null;
}

export async function pickPdfFiles(): Promise<string[]> {
  const selected = await open({
    directory: false,
    multiple: true,
    title: strings.dialogs.pickPdfsTitle,
    filters: [
      {
        name: strings.dialogs.pdfFilterName,
        extensions: ["pdf"],
      },
    ],
  });
  if (Array.isArray(selected)) return selected;
  if (typeof selected === "string") return [selected];
  return [];
}

export async function pickInputFolders(): Promise<string[]> {
  const selected = await open({
    directory: true,
    multiple: true,
    title: "Escolher pasta com PDFs",
  });
  if (Array.isArray(selected)) return selected;
  if (typeof selected === "string") return [selected];
  return [];
}

export async function onConversionProgress(
  handler: (events: ConversionProgressEvent[]) => void,
): Promise<UnlistenFn> {
  return listen<ConversionProgressEvent[] | ConversionProgressEvent>(
    PROGRESS_EVENT,
    (ev) => {
      const payload = ev.payload;
      handler(Array.isArray(payload) ? payload : [payload]);
    },
  );
}

export interface FileDropHandlers {
  onDragStateChange: (dragging: boolean) => void;
  onDrop: (paths: string[]) => void;
}

export async function onNativeFileDrop(
  handlers: FileDropHandlers,
): Promise<UnlistenFn> {
  return getCurrentWebview().onDragDropEvent((event) => {
    if (event.payload.type === "enter" || event.payload.type === "over") {
      handlers.onDragStateChange(true);
    } else if (event.payload.type === "leave") {
      handlers.onDragStateChange(false);
    } else if (event.payload.type === "drop") {
      handlers.onDragStateChange(false);
      handlers.onDrop(event.payload.paths);
    }
  });
}
