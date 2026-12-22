import { describe, expect, test } from "bun:test";

import {
  applyLiveJobEvent,
  describeLiveJob,
  externalConvertRows,
  friendlyJobMessage,
  liveDocumentKind,
  resolveLiveAction,
  settleChatJobs,
  shouldRefreshFromLiveEvent,
  type LiveEvent,
  type LiveJobEvent,
  type LiveJobState,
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
    expect(shouldRefreshFromLiveEvent(progressOnly).converterJob).toBe(false);
  });

  test("open always acts because it keeps the page; show is offered over unsaved work", () => {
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
    expect(resolveLiveAction(openEv, true)).toBe("execute");
    expect(resolveLiveAction(showEv, true)).toBe("offer");
  });

  test("never starts a conversion by itself", () => {
    const show = (files: string[]) =>
      ({ v: 1, run: "r", at: 1, type: "show", tool: "pdf-to-markdown", files }) as const;
    expect(resolveLiveAction(show(["/docs/a.pdf"]), false)).toBe("offer");
    expect(resolveLiveAction(show([]), false)).toBe("execute");
  });

  test("identifies PDF and Markdown document paths across POSIX and Windows", () => {
    expect(liveDocumentKind("/docs/a.PDF")).toBe("pdf");
    expect(liveDocumentKind("C:\\Users\\a\\nota.md")).toBe("note");
    expect(liveDocumentKind("/docs/nota.markdown")).toBe("note");
    expect(liveDocumentKind("/docs/script.sh")).toBeNull();
  });
});

describe("jobs that end outside the app", () => {
  test("closes only the chat's own running jobs when its agent stops", () => {
    const jobs = [
      jobEvent({ run: "chat-1", origin: "chat", phase: "progress" }),
      jobEvent({ run: "cli-1", origin: "cli", phase: "progress" }),
      jobEvent({ run: "chat-2", origin: "chat", phase: "done" }),
    ].reduce<LiveJobState[]>((all, ev) => applyLiveJobEvent(all, ev), []);
    expect(settleChatJobs(jobs).map((j) => j.phase)).toEqual(["failed", "progress", "done"]);
  });

  test("lists a finished batch in the queue, and nothing while it runs", () => {
    const base = { origin: "cli", tool: "convert", inputs: ["/a.pdf", "/b.pdf"] } as const;
    const ev = (over: Partial<LiveJobEvent>) =>
      jobEvent({ ...base, inputs: [...base.inputs], ...over });
    expect(externalConvertRows(ev({ phase: "progress" }))).toEqual([]);
    const done = externalConvertRows(ev({ phase: "done", outputs: ["/A.md", "/B.md"] }));
    expect(done.map((r) => [r.source, r.status, r.note])).toEqual([
      ["/a.pdf", "written", "/A.md"],
      ["/b.pdf", "written", "/B.md"],
    ]);
    expect(externalConvertRows(ev({ origin: "app", phase: "done", outputs: ["/A.md"] }))).toEqual([]);
  });

  test("never guesses which file of a batch failed", () => {
    const part = externalConvertRows(
      jobEvent({
        origin: "cli",
        tool: "convert",
        phase: "failed",
        inputs: ["/a.pdf", "/b.pdf"],
        outputs: ["/B.md"],
        message: "1 of 2 file(s) failed",
      }),
    );
    expect(part.map((r) => [r.note, r.status])).toEqual([["/B.md", "written"]]);
    expect(friendlyJobMessage("1 of 2 file(s) failed")).toBe("1 de 2 arquivos não deu certo.");
    expect(friendlyJobMessage("sem espaço")).toBe("sem espaço");
  });
});
