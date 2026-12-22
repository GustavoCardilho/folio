import { describe, expect, test } from "bun:test";
import { renderToStaticMarkup } from "react-dom/server";

import type { FromWorker, ToWorker } from "./note.worker";
import { parseNote } from "./parse";
import { startParsing, type ParseState, type WorkerLike } from "./parse-client";
import { renderTree } from "./render";

/** The note of finding 6: 24 KB that take seconds to parse. */
const CRAFTED = "*a_ ".repeat(6000);

describe("parseNote", () => {
  test("a leading h1 becomes the title and leaves the body", () => {
    const { title, chunks, headings } = parseNote("\n# A *b*[^1]\n\ntexto\n\n## A b\n\n[^1]: nota");
    expect(renderToStaticMarkup(renderTree(title!))).toContain("A <em>b</em><sup>");
    expect(JSON.stringify(chunks)).not.toContain('"h1"');
    expect(headings.map(({ level, text }) => [level, text])).toEqual([[1, "A b1"], [2, "A b"]]);
    expect(new Set(headings.map(({ id }) => id)).size).toBe(2);
    for (const body of ["texto\n\n# A", "## A", "    # código", "#tag", "```\n# a\n```", ""]) {
      expect(parseNote(body).title).toBeNull();
    }
  });

  test("the pieces hold the whole note, in order", () => {
    const { chunks } = parseNote(Array.from({ length: 3000 }, (_, i) => `p${i} *x*`).join("\n\n"));
    expect(chunks.length).toBeGreaterThan(5);
    const texts = chunks.flat().map((block) => /p\d+/.exec(JSON.stringify(block))![0]);
    expect(texts).toEqual(Array.from({ length: 3000 }, (_, i) => `p${i}`));
  });

  test("absurd nesting is refused", () => {
    expect(() => parseNote(">".repeat(2000) + " x")).toThrow();
    expect(() => parseNote(">".repeat(30) + " x")).not.toThrow();
  });
});

describe("startParsing", () => {
  const run = (markdown: string, limitMs?: number) =>
    new Promise<ParseState>((resolve) => {
      const job = startParsing(
        markdown,
        (state) => (state.status === "ready" && !state.complete ? job.next() : resolve(state)),
        { limitMs },
      );
    });

  test("a real worker delivers every piece on request", async () => {
    const state = await run("# T\n\n" + "a *b*\n\n".repeat(2000));
    if (state.status !== "ready") throw new Error(state.status);
    expect(state.chunks.flat()).toHaveLength(2000);
    expect(state.title?.tagName).toBe("h1");
  });

  test("a note that takes too long is given up, without holding this thread", async () => {
    let ticks = 0;
    const ticking = setInterval(() => (ticks += 1), 10);
    const state = await run(CRAFTED, 300);
    clearInterval(ticking);
    expect(state).toEqual({ status: "failed", reason: "slow" });
    expect(ticks).toBeGreaterThan(10);
  });

  test("a cancelled job terminates its worker and never reports", () => {
    let terminated = 0;
    const sent: ToWorker[] = [];
    const worker: WorkerLike = {
      postMessage: (message: ToWorker) => sent.push(message),
      terminate: () => (terminated += 1),
      onmessage: null,
      onerror: null,
    };
    const states: ParseState[] = [];
    const job = startParsing("x", (state) => states.push(state), { create: () => worker });
    const deliver = worker.onmessage as unknown as (event: { data: FromWorker }) => void;
    job.cancel();
    deliver({ data: { kind: "start", title: null, headings: [], chunk: [], more: false } });
    job.next();
    expect([states.length, terminated, sent.length]).toEqual([0, 1, 1]);
  });
});
