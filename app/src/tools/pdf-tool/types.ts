/** Shared contracts between Rust (`pdf_view.rs`, `pdf_tools.rs`) and the UI. */

export type PdfToolErrorCode =
  | "missing"
  | "encrypted"
  | "wrong_password"
  | "restricted"
  | "not_encrypted"
  | "already_protected"
  | "weak_password"
  | "range_empty"
  | "range_invalid_part"
  | "range_out_of_bounds"
  | "range_reversed"
  | "too_many_parts"
  | "unreadable"
  | "output_is_input"
  | "output_exists"
  | "write_failed"
  | "page_out_of_range"
  | "unsupported_text"
  | "invalid_image"
  | "invalid_options"
  | "cancelled"
  | "busy"
  | "not_found"
  | "internal";

export interface PdfToolError {
  code: PdfToolErrorCode;
  path: string | null;
  detail: string | null;
  part: string | null;
  page: number | null;
  pages: number | null;
  start: number | null;
  end: number | null;
  count: number | null;
  max: number | null;
}

export interface PageSize {
  width: number;
  height: number;
}

export interface Rect {
  x0: number;
  y0: number;
  x1: number;
  y1: number;
}

export interface TextLine {
  text: string;
  bbox: Rect;
}

export interface SearchHit {
  boxes: Rect[];
}

export interface PageSearchHits {
  page: number;
  hits: SearchHit[];
}

export interface OutlineItem {
  title: string;
  page: number | null;
  children: OutlineItem[];
}

export interface PdfViewInfo {
  id: string;
  path: string;
  pages: PageSize[];
  outline: OutlineItem[];
  bytes: number;
  modifiedMs: number;
}

export interface PageRange {
  start: number;
  end: number;
}

export type SplitModeInput =
  | { mode: "ranges"; ranges: string }
  | { mode: "every"; count: number }
  | { mode: "eachPage" }
  | { mode: "extract"; ranges: string };

export type SplitPlanRequest = {
  stem: string;
  pages: number;
} & SplitModeInput;

export interface PlannedPart {
  name: string;
  ranges: PageRange[];
  pageCount: number;
}

export type SplitPdfRequest = {
  input: string;
  password: string | null;
  outDir: string;
  replace: boolean;
} & SplitModeInput;

export interface SplitProgress {
  phase: "writing" | "finalizing";
  done: number;
  total: number;
}

export interface SplitPartReport {
  output: string;
  pages: number;
  bytes: number;
  ranges: PageRange[];
}

export interface SplitReport {
  parts: SplitPartReport[];
  totalPages: number;
  totalBytes: number;
  signedInput: boolean;
}

export interface ProtectPdfRequest {
  input: string;
  currentPassword: string | null;
  newPassword: string;
  output: string;
  replace: boolean;
}

export interface UnlockPdfRequest {
  input: string;
  password: string | null;
  output: string;
  replace: boolean;
}

export interface SecurityReport {
  output: string;
  pages: number;
  bytes: number;
  signedInput: boolean;
}

export type SinglePdfProblem = "encrypted" | "wrong_password" | "unreadable" | "missing";

export interface SinglePdfSummary {
  path: string;
  pages: number | null;
  bytes: number;
  problem: SinglePdfProblem | null;
}

export type EncryptionState = "none" | "locked" | "restricted";

export interface PdfInfo {
  path: string;
  bytes: number;
  encryption: EncryptionState;
  pages: number | null;
  pageSizes: PageSize[];
  title: string | null;
  author: string | null;
  signed: boolean | null;
}

export type Turn = "right" | "half" | "left";

export interface PageEdit {
  source: number;
  turn: Turn | null;
}

export type StampLayer = "over" | "under";

export type WatermarkPosition =
  | "topLeft"
  | "topCenter"
  | "topRight"
  | "middleLeft"
  | "center"
  | "middleRight"
  | "bottomLeft"
  | "bottomCenter"
  | "bottomRight"
  | "tiled";

export type WatermarkContentInput =
  | { kind: "text"; text: string }
  | { kind: "image"; path: string };

export interface WatermarkInput {
  content: WatermarkContentInput;
  opacity: number;
  angle: number;
  size: number;
  color: string;
  position: WatermarkPosition;
  layer: StampLayer;
  pages: string | null;
}

export type NumberPosition =
  | "topLeft"
  | "topCenter"
  | "topRight"
  | "bottomLeft"
  | "bottomCenter"
  | "bottomRight";

export interface NumberingInput {
  position: NumberPosition;
  template: string;
  startNumber: number;
  pages: string | null;
  size: number;
  margin: number;
  color: string;
}

export type StampInput =
  | ({ kind: "watermark" } & WatermarkInput)
  | ({ kind: "numbering" } & NumberingInput);

export interface EditProgress {
  phase: "processing" | "saving";
  done: number;
  total: number;
}

export interface EditReport {
  output: string;
  pages: number;
  bytes: number;
  signedInput: boolean;
}

export interface RotatePdfRequest {
  input: string;
  password: string | null;
  pages: string | null;
  turn: Turn;
  output: string;
  replace: boolean;
}

export interface OrganizePdfRequest {
  input: string;
  password: string | null;
  edits: PageEdit[];
  output: string;
  replace: boolean;
}

export interface WatermarkPdfRequest {
  input: string;
  password: string | null;
  watermark: WatermarkInput;
  output: string;
  replace: boolean;
}

export interface NumberPagesPdfRequest {
  input: string;
  password: string | null;
  numbering: NumberingInput;
  output: string;
  replace: boolean;
}
