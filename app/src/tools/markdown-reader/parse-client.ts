import type { Element, ElementContent } from "hast";

import type { FromWorker, ToWorker } from "./note.worker";
import type { NoteHeading } from "./parse";

/** How long a note may take to parse. A 1 MB note needs about 2 s on a common laptop. */
export const PARSE_LIMIT_MS = 10_000;

export type ParseState =
  | { status: "parsing" }
  /** `complete` is false while pieces are still being added to `chunks`. */
  | { status: "ready"; title: Element | null; headings: NoteHeading[]; chunks: ElementContent[][]; complete: boolean }
  | { status: "failed"; reason: "slow" | "complex" };

export type WorkerLike = Pick<Worker, "postMessage" | "terminate" | "onmessage" | "onerror">;

// Vite emits this as a file of its own, which the app's CSP (`script-src 'self'`) allows.
const createWorker = (): WorkerLike =>
  new Worker(new URL("./note.worker.ts", import.meta.url), { type: "module" });

export interface ParseJob {
  /** Ask for the next piece, once the previous one is on screen. */
  next: () => void;
  /** Stop, terminating the worker. Nothing is reported afterwards. */
  cancel: () => void;
}

/** Parses a note in its own worker, reporting each step to `onState`. */
export function startParsing(
  markdown: string,
  onState: (state: ParseState) => void,
  { limitMs = PARSE_LIMIT_MS, create = createWorker }: { limitMs?: number; create?: () => WorkerLike } = {},
): ParseJob {
  const worker = create();
  let live = true;
  let state: ParseState = { status: "parsing" };

  const stop = () => {
    live = false;
    clearTimeout(timer);
    worker.onmessage = null;
    worker.onerror = null;
    worker.terminate();
  };
  const fail = (reason: "slow" | "complex") => {
    if (!live) return;
    stop();
    onState({ status: "failed", reason });
  };
  const timer = setTimeout(() => fail("slow"), limitMs);

  // `parseNote` reports its own failures: this is a worker that could not load or run.
  worker.onerror = (event) => {
    console.error("note worker:", event instanceof ErrorEvent ? event.message : event);
    fail("complex");
  };
  worker.onmessage = ({ data }: MessageEvent<FromWorker>) => {
    if (!live) return;
    if (data.kind === "failed") return fail("complex");
    clearTimeout(timer);
    if (data.kind === "start") {
      const { title, headings, chunk, more } = data;
      state = { status: "ready", title, headings, chunks: [chunk], complete: !more };
    } else if (state.status === "ready") {
      state = { ...state, chunks: [...state.chunks, data.chunk], complete: !data.more };
    }
    if (!data.more) stop();
    onState(state);
  };

  const send = (message: ToWorker) => worker.postMessage(message);
  send({ markdown });
  return {
    next: () => {
      if (live) send({ next: true });
    },
    cancel: stop,
  };
}
