export interface AppConfig {
  vault: string | null;
  folder: string;
}

export interface ConvertOptionsState {
  keepAlignment: boolean;
  noImages: boolean;
  overwrite: boolean;
}

export type FileProgressStatus =
  | "queued"
  | "converting"
  | "written"
  | "skipped"
  | "error"
  | "cancelled";

export type SkipReason =
  | "already_exists"
  | "duplicate_in_batch"
  | "ambiguous_note";

export type QueueFilter = "all" | FileProgressStatus;

export interface InputExpansion {
  pdfs: string[];
  ignored: number;
}

export interface ConvertFileItem {
  id: string;
  path: string;
}

export interface ConvertBatchRequest {
  files: ConvertFileItem[];
  keepAlignment: boolean;
  noImages: boolean;
  overwrite: boolean;
}

export interface ConversionProgressEvent {
  id: string;
  source: string;
  status: FileProgressStatus;
  skipReason?: SkipReason | null;
  note: string | null;
  title: string | null;
  figures: number | null;
  warnings: string[];
  error: string | null;
}

export interface FileRow {
  id: string;
  source: string;
  fileName: string;
  status: FileProgressStatus;
  skipReason?: SkipReason | null;
  note: string | null;
  title: string | null;
  figures: number | null;
  warnings: string[];
  error: string | null;
}

export interface Notice {
  kind: "info" | "error";
  message: string;
}

export interface AppState {
  loading: boolean;
  config: AppConfig;
  options: ConvertOptionsState;
  rows: FileRow[];
  isDragging: boolean;
  notice: Notice | null;
}
