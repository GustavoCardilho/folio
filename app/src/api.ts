import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { getCurrentWebview } from "@tauri-apps/api/webview";
import { open, save } from "@tauri-apps/plugin-dialog";
import { strings } from "./i18n.ts";
import type {
  AppConfig,
  ConversionProgressEvent,
  ConvertBatchRequest,
  InputExpansion,
} from "./types.ts";
import type { NoteDocument, NoteSummary } from "./tools/markdown-reader/types.ts";
import type {
  MergeProgress,
  MergeReport,
  PdfSummary,
} from "./tools/merge-pdf/types.ts";
import type {
  EditProgress,
  EditReport,
  NumberPagesPdfRequest,
  OrganizePdfRequest,
  PageSearchHits,
  PdfInfo,
  PdfViewInfo,
  PlannedPart,
  ProtectPdfRequest,
  RotatePdfRequest,
  SecurityReport,
  SinglePdfSummary,
  SplitPdfRequest,
  SplitPlanRequest,
  SplitProgress,
  SplitReport,
  StampInput,
  TextLine,
  UnlockPdfRequest,
  WatermarkPdfRequest,
} from "./tools/pdf-tool/types.ts";

const PROGRESS_EVENT = "conversion-progress";
const MERGE_PROGRESS_EVENT = "merge-progress";
const SPLIT_PROGRESS_EVENT = "split-progress";
const EDIT_PROGRESS_EVENT = "edit-progress";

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

/** Notes in the destination folder, newest first. */
export async function listNotes(): Promise<NoteSummary[]> {
  return invoke<NoteSummary[]>("list_notes");
}

/** Rejects with a `NoteError`. */
export async function readNote(path: string): Promise<NoteDocument> {
  return invoke<NoteDocument>("read_note", { path });
}

/** Rejects with a `NoteError`. */
export async function readNoteImage(notePath: string, target: string): Promise<Uint8Array<ArrayBuffer>> {
  // Tauri sends an array of numbers when its custom protocol is blocked by the CSP.
  const bytes = await invoke<ArrayBuffer | number[]>("read_note_image", { notePath, target });
  return new Uint8Array(bytes);
}

/** The path of the note a link points to, or null when it is missing or out of reach. */
export async function resolveNoteLink(notePath: string, target: string): Promise<string | null> {
  return invoke<string | null>("resolve_note_link", { notePath, target });
}

/** Open a web or mail link in the system's app. */
export async function openExternal(url: string): Promise<void> {
  return invoke<void>("open_external", { url });
}

/** Inspect PDFs in order, returning one summary per input path. */
export async function inspectPdfs(paths: string[]): Promise<PdfSummary[]> {
  return invoke<PdfSummary[]>("inspect_pdfs", { paths });
}

/** Merge `inputs` into `output`. Rejects with a `MergeError`. */
export async function mergePdfs(inputs: string[], output: string): Promise<MergeReport> {
  return invoke<MergeReport>("merge_pdfs", { inputs, output });
}

export async function cancelMerge(): Promise<void> {
  return invoke<void>("cancel_merge");
}

/** Inspect one PDF with an optional password. Never logs or persists passwords. */
export async function inspectPdf(
  path: string,
  password: string | null = null,
): Promise<SinglePdfSummary> {
  return invoke<SinglePdfSummary>("inspect_pdf", { path, password });
}

/** Detailed PDF metadata (encryption, signature presence, page sizes, title/author). */
export async function pdfInfo(
  path: string,
  password: string | null = null,
): Promise<PdfInfo> {
  return invoke<PdfInfo>("pdf_info", { path, password });
}

/** Preview the exact output files of a split plan without writing to disk. */
export async function planSplitPdf(request: SplitPlanRequest): Promise<PlannedPart[]> {
  return invoke<PlannedPart[]>("plan_split_pdf", { request });
}

/** Split one PDF into parts. Rejects with a `PdfToolError`. */
export async function splitPdf(request: SplitPdfRequest): Promise<SplitReport> {
  return invoke<SplitReport>("split_pdf", { request });
}

/** Encrypt one PDF with AES-256. Rejects with a `PdfToolError`. */
export async function protectPdf(request: ProtectPdfRequest): Promise<SecurityReport> {
  return invoke<SecurityReport>("protect_pdf", { request });
}

/** Save an unencrypted copy of one PDF. Rejects with a `PdfToolError`. */
export async function unlockPdf(request: UnlockPdfRequest): Promise<SecurityReport> {
  return invoke<SecurityReport>("unlock_pdf", { request });
}

/** Rotate all or selected pages of a PDF. Rejects with a `PdfToolError`. */
export async function rotatePdf(request: RotatePdfRequest): Promise<EditReport> {
  return invoke<EditReport>("rotate_pdf", { request });
}

/** Reorder, delete, duplicate and rotate pages of a PDF. Rejects with a `PdfToolError`. */
export async function organizePdf(request: OrganizePdfRequest): Promise<EditReport> {
  return invoke<EditReport>("organize_pdf", { request });
}

/** Apply a text or image watermark to a PDF. Rejects with a `PdfToolError`. */
export async function watermarkPdf(request: WatermarkPdfRequest): Promise<EditReport> {
  return invoke<EditReport>("watermark_pdf", { request });
}

/** Stamp page numbers onto a PDF. Rejects with a `PdfToolError`. */
export async function numberPagesPdf(request: NumberPagesPdfRequest): Promise<EditReport> {
  return invoke<EditReport>("number_pages_pdf", { request });
}

export async function onEditProgress(
  handler: (progress: EditProgress) => void,
): Promise<UnlistenFn> {
  return listen<EditProgress>(EDIT_PROGRESS_EVENT, (ev) => {
    handler(ev.payload);
  });
}

export async function cancelPdfTool(): Promise<void> {
  return invoke<void>("cancel_pdf_tool");
}

export async function onSplitProgress(
  handler: (progress: SplitProgress) => void,
): Promise<UnlistenFn> {
  return listen<SplitProgress>(SPLIT_PROGRESS_EVENT, (ev) => {
    handler(ev.payload);
  });
}

/** Open a PDF for viewing in the backend and receive an opaque document handle. */
export async function pdfViewOpen(
  path: string,
  password: string | null = null,
): Promise<PdfViewInfo> {
  return invoke<PdfViewInfo>("pdf_view_open", { path, password });
}

/** Close an open PDF viewer handle, releasing its backend document and auth state. */
export async function pdfViewClose(id: string): Promise<boolean> {
  return invoke<boolean>("pdf_view_close", { id });
}

/** Render a 1-based page to raw PNG bytes over binary IPC (never base64). */
export async function pdfViewRender(
  id: string,
  page: number,
  scale: number,
): Promise<Uint8Array<ArrayBuffer>> {
  const bytes = await invoke<ArrayBuffer | number[]>("pdf_view_render", { id, page, scale });
  return new Uint8Array(bytes);
}

/** Render a live watermark or page-number preview of a 1-based page to PNG bytes (never base64). */
export async function pdfViewPreview(
  id: string,
  page: number,
  scale: number,
  stamp: StampInput,
): Promise<Uint8Array<ArrayBuffer>> {
  const bytes = await invoke<ArrayBuffer | number[]>("pdf_view_preview", {
    id,
    page,
    scale,
    stamp,
  });
  return new Uint8Array(bytes);
}

/** Extract reading-order text lines and CropBox-relative boxes for one page. */
export async function pdfViewText(id: string, page: number): Promise<TextLine[]> {
  return invoke<TextLine[]>("pdf_view_text", { id, page });
}

/** Search text across every page of an open PDF handle. */
export async function pdfViewSearch(id: string, query: string): Promise<PageSearchHits[]> {
  return invoke<PageSearchHits[]>("pdf_view_search", { id, query });
}

/** Check whether the PDF backing `id` changed or vanished on disk. */
export async function pdfViewCheckChanged(id: string): Promise<boolean> {
  return invoke<boolean>("pdf_view_check_changed", { id });
}

/** Open a PDF in the system's default viewer. */
export async function openPdf(path: string): Promise<void> {
  return invoke<void>("open_pdf", { path });
}

/** Highlight a file in the system's file manager. */
export async function revealFile(path: string): Promise<void> {
  return invoke<void>("reveal_file", { path });
}

export async function pickSavePdfPath(
  defaultPath?: string,
  title = "Salvar PDF mesclado",
): Promise<string | null> {
  const selected = await save({
    title,
    defaultPath,
    filters: [
      {
        name: strings.dialogs.pdfFilterName,
        extensions: ["pdf"],
      },
    ],
  });
  return typeof selected === "string" ? selected : null;
}

export async function pickSinglePdfFile(title = "Escolher um PDF"): Promise<string | null> {
  const selected = await open({
    directory: false,
    multiple: false,
    title,
    filters: [
      {
        name: strings.dialogs.pdfFilterName,
        extensions: ["pdf"],
      },
    ],
  });
  return typeof selected === "string" ? selected : null;
}

export async function pickOutputFolder(
  defaultPath?: string | null,
  title = "Escolher pasta de destino",
): Promise<string | null> {
  const selected = await open({
    directory: true,
    multiple: false,
    title,
    defaultPath: defaultPath ?? undefined,
  });
  return typeof selected === "string" ? selected : null;
}

export async function pickWatermarkImage(title = "Escolher imagem para marca d'água"): Promise<string | null> {
  const selected = await open({
    directory: false,
    multiple: false,
    title,
    filters: [{ name: "Imagens (PNG ou JPEG)", extensions: ["png", "jpg", "jpeg"] }],
  });
  return typeof selected === "string" ? selected : null;
}

export async function onMergeProgress(
  handler: (progress: MergeProgress) => void,
): Promise<UnlistenFn> {
  return listen<MergeProgress>(MERGE_PROGRESS_EVENT, (ev) => {
    handler(ev.payload);
  });
}

export async function pickMarkdownFile(): Promise<string | null> {
  const selected = await open({
    directory: false,
    multiple: false,
    title: "Escolher uma nota",
    filters: [{ name: "Notas Markdown", extensions: ["md", "markdown"] }],
  });
  return typeof selected === "string" ? selected : null;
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

export async function pickChatFiles(): Promise<string[]> {
  const selected = await open({
    directory: false,
    multiple: true,
    title: "Anexar arquivos ao chat",
    filters: [
      {
        name: "PDFs e notas Markdown",
        extensions: ["pdf", "md", "markdown"],
      },
    ],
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

/** A page that takes some of the dropped files for itself, before everyone else. */
export interface FileDropClaim extends FileDropHandlers {
  accepts: (path: string) => boolean;
}

/** A region (such as the chat composer) that takes drops landing inside its bounds. */
export interface PositionedDropZone extends FileDropHandlers {
  contains: (clientX: number, clientY: number) => boolean;
}

let dropClaim: FileDropClaim | null = null;
const dropZones = new Set<PositionedDropZone>();

/**
 * Take the files `claim.accepts` from every `onNativeFileDrop` listener until
 * the returned function is called. The other files still reach them.
 */
export function claimFileDrops(claim: FileDropClaim): () => void {
  dropClaim = claim;
  return () => {
    if (dropClaim === claim) dropClaim = null;
  };
}

/** Register a positioned drop target (e.g. the chat panel) checked before page-level drops. */
export function registerDropZone(zone: PositionedDropZone): () => void {
  dropZones.add(zone);
  return () => {
    zone.onDragStateChange(false);
    dropZones.delete(zone);
  };
}

function findDropZone(position?: { x: number; y: number }): PositionedDropZone | null {
  if (!position || dropZones.size === 0) return null;
  const dpr = typeof window !== "undefined" && window.devicePixelRatio > 0 ? window.devicePixelRatio : 1;
  const x = position.x / dpr;
  const y = position.y / dpr;
  for (const zone of dropZones) {
    if (zone.contains(x, y)) return zone;
  }
  return null;
}

export async function onNativeFileDrop(
  handlers: FileDropHandlers,
): Promise<UnlistenFn> {
  // Only "enter" and "drop" carry the paths, so "over" follows what "enter" decided.
  let claimed = false;
  let activeZone: PositionedDropZone | null = null;
  return getCurrentWebview().onDragDropEvent((event) => {
    const claim = dropClaim;
    if (event.payload.type === "enter" || event.payload.type === "over") {
      const zone = findDropZone(event.payload.position);
      if (zone !== activeZone) {
        activeZone?.onDragStateChange(false);
        activeZone = zone;
      }
      if (zone) {
        claim?.onDragStateChange(false);
        handlers.onDragStateChange(false);
        zone.onDragStateChange(true);
        return;
      }
      if (event.payload.type === "enter") {
        claimed = claim !== null && event.payload.paths.some(claim.accepts);
      }
      if (claimed) claim?.onDragStateChange(true);
      else handlers.onDragStateChange(true);
    } else if (event.payload.type === "leave") {
      activeZone?.onDragStateChange(false);
      activeZone = null;
      claim?.onDragStateChange(false);
      handlers.onDragStateChange(false);
    } else if (event.payload.type === "drop") {
      const zone = findDropZone(event.payload.position) ?? activeZone;
      activeZone?.onDragStateChange(false);
      activeZone = null;
      claim?.onDragStateChange(false);
      handlers.onDragStateChange(false);
      if (zone) {
        if (event.payload.paths.length > 0) zone.onDrop(event.payload.paths);
        return;
      }
      const mine: string[] = [];
      const others: string[] = [];
      for (let i = 0; i < event.payload.paths.length; i += 1) {
        const path = event.payload.paths[i];
        if (claim && claim.accepts(path)) mine.push(path);
        else others.push(path);
      }
      if (claim && mine.length > 0) claim.onDrop(mine);
      if (others.length > 0) handlers.onDrop(others);
    }
  });
}
