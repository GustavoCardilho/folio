/** One note in the library, from its frontmatter (`list_notes`). */
export interface NoteSummary {
  path: string;
  fileName: string;
  /** Subfolder inside the destination, "" at its root. */
  folder: string;
  title: string;
  authors: string[];
  year: string | null;
  modifiedMs: number;
}

export interface NoteProperty {
  key: string;
  value: string | string[];
}

/** One note, whole (`read_note`). `head + body` is the file as written. */
export interface NoteDocument {
  path: string;
  fileName: string;
  head: string;
  body: string;
  properties: NoteProperty[];
  modifiedMs: number;
}

/** What Rust rejects with when a note or image cannot be read. */
export interface NoteError {
  kind: "notFound" | "notMarkdown" | "notText" | "tooLarge" | "denied" | "io";
  detail?: string;
}
