import { describe, expect, test } from "bun:test";

import {
  applyLiveJobEvent,
  describeLiveJob,
  liveDocumentKind,
  resolveLiveAction,
  shouldRefreshFromLiveEvent,
  type LiveEvent,
  type LiveJobEvent,
} from "./live-events";

function jobEvent(overrides: Partial<LiveJobEvent> = {}): LiveJobEvent {
  return {
    v: 1,
    run: "run-1",
    at: 1000,
    type: "job",
    origin: "cli",
    tool: "merge",
    phase: "started",
    inputs: ["/docs/a.pdf", "/docs/b.pdf"],
    outputs: [],
    done: 0,
    total: 2,
    message: null,
    ...overrides,
  };
}

describe("live job cards", () => {
  test("tracks one card per run and updates it in place across phases", () => {
    let jobs = applyLiveJobEvent([], jobEvent({ phase: "started", done: 0, total: 3 }));
    expect(jobs).toHaveLength(1);
    expect(jobs[0].phase).toBe("started");

    jobs = applyLiveJobEvent(jobs, jobEvent({ phase: "progress", done: 2, total: 3, at: 1500 }));
    expect(jobs).toHaveLength(1);
    expect(jobs[0].done).toBe(2);

    jobs = applyLiveJobEvent(
      jobs,
      jobEvent({ phase: "done", done: 3, total: 3, outputs: ["/docs/out.pdf"], at: 2000 }),
    );
    expect(jobs).toHaveLength(1);
    expect(jobs[0].phase).toBe("done");
    expect(jobs[0].outputs).toEqual(["/docs/out.pdf"]);
  });

  test("ignores app-origin jobs so they are never announced twice", () => {
    const jobs = applyLiveJobEvent([], jobEvent({ origin: "app", phase: "done" }));
    expect(jobs).toHaveLength(0);
  });

  test("keeps separate runs as distinct cards", () => {
    let jobs = applyLiveJobEvent([], jobEvent({ run: "r1", tool: "merge" }));
    jobs = applyLiveJobEvent(jobs, jobEvent({ run: "r2", tool: "split", origin: "chat" }));
    expect(jobs.map((j) => j.run)).toEqual(["r1", "r2"]);
  });

  test("describes running, done and failed jobs in friendly Portuguese", () => {
    const running = describeLiveJob({
      run: "r1",
      origin: "cli",
      tool: "split",
      phase: "progress",
      inputs: ["/docs/a.pdf"],
      outputs: [],
      done: 1,
      total: 4,
      message: null,
      startedAt: 100,
      updatedAt: 200,
    });
    expect(running.tone).toBe("progress");
    expect(running.title).toContain("Dividindo");

    const done = describeLiveJob({
      run: "r2",
      origin: "chat",
      tool: "note",
      phase: "done",
      inputs: [],
      outputs: ["/vault/Resumo.md"],
      done: 1,
      total: 1,
      message: null,
      startedAt: 100,
      updatedAt: 200,
    });
    expect(done.tone).toBe("success");
    expect(done.primaryOutput).toEqual({ path: "/vault/Resumo.md", kind: "note" });

    const failed = describeLiveJob({
      run: "r3",
      origin: "cli",
      tool: "protect",
      phase: "failed",
      inputs: ["/docs/a.pdf"],
      outputs: [],
      done: 0,
      total: 1,
      message: "Arquivo não encontrado",
      startedAt: 100,
      updatedAt: 200,
    });
    expect(failed.tone).toBe("error");
    expect(failed.subtitle).toBe("Arquivo não encontrado");
  });
});

describe("live refresh and unsaved-work protection", () => {
  test("refreshes library, recents, converter queue and chat outputs appropriately", () => {
    const appSplitDone = jobEvent({
      origin: "app",
      tool: "split",
      phase: "done",
      outputs: ["/docs/part1.pdf"],
    });
    expect(shouldRefreshFromLiveEvent(appSplitDone)).toEqual({
      notes: false,
      pdfs: ["/docs/part1.pdf"],
      converterJob: false,
      chatOutputs: [],
    });

    const chatConvertDone = jobEvent({
      origin: "chat",
      tool: "convert",
      phase: "done",
      outputs: ["/vault/Artigo.md"],
    });
    expect(shouldRefreshFromLiveEvent(chatConvertDone)).toEqual({
      notes: true,
      pdfs: [],
      converterJob: true,
      chatOutputs: ["/vault/Artigo.md"],
    });

    const progressOnly = jobEvent({ origin: "cli", tool: "convert", phase: "progress" });
    expect(shouldRefreshFromLiveEvent(progressOnly).notes).toBe(false);
    expect(shouldRefreshFromLiveEvent(progressOnly).converterJob).toBe(true);
  });

  test("executes open and show immediately only when there is no unsaved work", () => {
    const openEv: LiveEvent = { v: 1, run: "r1", at: 0, type: "open", path: "/docs/a.pdf", page: 2 };
    const showEv: LiveEvent = {
      v: 1,
      run: "r2",
      at: 0,
      type: "show",
      tool: "protect-pdf",
      files: ["/docs/a.pdf"],
    };
    expect(resolveLiveAction(openEv, false)).toBe("execute");
    expect(resolveLiveAction(showEv, false)).toBe("execute");
    expect(resolveLiveAction(openEv, true)).toBe("offer");
    expect(resolveLiveAction(showEv, true)).toBe("offer");
  });

  test("identifies PDF and Markdown document paths across POSIX and Windows", () => {
    expect(liveDocumentKind("/docs/a.PDF")).toBe("pdf");
    expect(liveDocumentKind("C:\\Users\\a\\nota.md")).toBe("note");
    expect(liveDocumentKind("/docs/nota.markdown")).toBe("note");
    expect(liveDocumentKind("/docs/script.sh")).toBeNull();
  });
});
