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
