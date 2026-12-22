import type { ElementContent } from "hast";

import { parseNote, type ParsedNote } from "./parse";

/** The page sends the note first, then `next` for each further piece. */
export type ToWorker = { markdown: string } | { next: true };

export type FromWorker =
  | ({ kind: "start"; chunk: ElementContent[]; more: boolean } & Pick<ParsedNote, "title" | "headings">)
  | { kind: "chunk"; chunk: ElementContent[]; more: boolean }
  | { kind: "failed" };

// The DOM types describe `self` as a window; only these two members are used.
const worker = self as unknown as {
  onmessage: ((event: MessageEvent<ToWorker>) => void) | null;
  postMessage: (message: FromWorker) => void;
};

let pending: ElementContent[][] = [];

worker.onmessage = ({ data }) => {
  if ("next" in data) {
    const chunk = pending.shift();
    if (chunk) worker.postMessage({ kind: "chunk", chunk, more: pending.length > 0 });
    return;
  }
  try {
    const { title, headings, chunks } = parseNote(data.markdown);
    const [chunk = [], ...rest] = chunks;
    pending = rest;
    worker.postMessage({ kind: "start", title, headings, chunk, more: rest.length > 0 });
  } catch {
    worker.postMessage({ kind: "failed" });
  }
};
