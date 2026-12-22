/** Contract between the Rust merge engine (`folio-pdf`) and the UI. */

export type PdfProblem = "encrypted" | "unreadable" | "missing";

export interface PdfSummary {
  path: string;
  pages: number | null;
  bytes: number;
  problem: PdfProblem | null;
}

export interface MergeReport {
  output: string;
  files: number;
  pages: number;
  bytes: number;
  /** Input paths whose digital signature no longer holds in the merged PDF. */
  signedInputs: string[];
}

export type MergeErrorCode =
  | "no_inputs"
  | "missing"
  | "encrypted"
  | "unreadable"
  | "output_is_input"
  | "write_failed"
  | "cancelled"
  | "busy"
  | "internal";

export interface MergeError {
  code: MergeErrorCode;
  path: string | null;
  detail: string | null;
}

export interface MergeProgress {
  phase: "reading" | "saving";
  done: number;
  total: number;
}

/** One row in the merge order list. Identity is `id`, never `path`. */
export interface MergeRow {
  id: string;
  path: string;
  fileName: string;
  folder: string;
  /** True while `inspect_pdfs` has not yet returned for this row. */
  inspecting: boolean;
  pages: number | null;
  bytes: number | null;
  problem: PdfProblem | null;
}
