import { describe, expect, test } from "bun:test";

import { applyNotice, changedSince, edgeCount, forgetOld, relativeTime, runProgress, settleWaiting, viewOfRecord, waitingFrom, type RunMap } from "./runs";
import type { FlowNotice, ItemSummary } from "./types";

const item = (name: string, file?: string): ItemSummary => ({ name, kind: "pdf", source: name, file });
const run_id = "r";
const queued: FlowNotice = { type: "run_queued", run_id, flow_id: "f", name: "F", trigger: { kind: "manual", files: [] }, test: true };
const play = (...notices: FlowNotice[]): RunMap =>
  notices.reduce<RunMap>((runs, n) => applyNotice(runs, n, 1), {});
const asks: FlowNotice = { type: "step_needs_password", run_id, node_id: "p", pause_id: "1", password_kind: "protect", file: null };

describe("a run seen live", () => {
  test("builds the record that history would keep", () => {
    const runs = play(
      queued,
      { type: "run_started", run_id, flow_id: "f", at_ms: 5 },
      { type: "step_running", run_id, node_id: "a", done: 1, total: 3 },
      {
        type: "step_done", run_id, node_id: "a", inputs: [item("x.pdf")], error_count: 0,
        outputs: { main: [item("y.pdf", "/tmp/run/y.pdf"), item("z.pdf")] }, saved: { "/tmp/run/y.pdf": "/out/y.pdf" },
      },
      { type: "step_skipped", run_id, node_id: "b" },
      { type: "step_running", run_id, node_id: "c", done: 0, total: 1 },
    );
    const { record, progress, queued: inLine } = runs.r;
    expect(inLine).toBe(false);
    expect(progress.a).toEqual({ done: 1, total: 3 });
    expect(edgeCount(record, { from: "a", output: "main", to: "b" })).toBe(2);
    expect(edgeCount(record, { from: "a", output: "error", to: "b" })).toBe(0);
    expect(edgeCount(record, { from: "c", output: "main", to: "b" })).toBeNull();
    expect(record.steps.a.outputs.main[0].file).toBe("/out/y.pdf");
    expect(runProgress(record, ["a", "b", "c", "d"])).toEqual({ done: 2, total: 4 });
    const end = applyNotice(runs, { type: "run_finished", run_id, flow_id: "f", status: "cancelled", at_ms: 9, saved_files: [], error: null });
    expect(end.r.record).toMatchObject({ status: "cancelled", finishedAtMs: 9 });
    expect(end.r.record.steps.c.status).toBe("cancelled");
  });

  test("pauses while a step waits, and the wait ends with its next word", () => {
    const runs = play(queued, asks);
    expect(runs.r.record.status).toBe("paused");
    const waiting = [waitingFrom(asks, runs)!];
    expect(waiting[0]).toMatchObject({ flowId: "f", flowName: "F", test: true });
    expect(settleWaiting(waiting, { type: "step_running", run_id, node_id: "other", done: 0, total: 1 })).toBe(waiting);
    const goesOn: FlowNotice = { type: "step_running", run_id, node_id: "p", done: 0, total: 1 };
    expect(settleWaiting(waiting, goesOn)).toEqual([]);
    expect(applyNotice(runs, goesOn).r.record.status).toBe("running");
  });

  test("leaves unknown runs and other notices alone", () => {
    const runs = play(queued);
    expect(applyNotice(runs, { type: "step_skipped", run_id: "x", node_id: "a" })).toBe(runs);
    expect(applyNotice(runs, { type: "flow_disabled", flow_id: "f", name: "F", reason: "failures" })).toBe(runs);
    expect(play(queued, { type: "run_dropped", run_id, flow_id: "f" })).toEqual({});
  });
});

test("old finished runs are forgotten, active ones never", () => {
  const view = (id: string, at: number, status: "running" | "failed") => ({
    ...viewOfRecord({ runId: id, flowId: "f", origin: "app", status, startedAtMs: at, aiCalls: 0, steps: {}, savedFiles: [] }),
  });
  const runs = { a: view("a", 1, "running"), b: view("b", 2, "failed"), c: view("c", 3, "failed") };
  expect(Object.keys(forgetOld(runs, 1))).toEqual(["a", "c"]);
  expect(changedSince({ ...runs.a.record, steps: { gone: {} as never } }, ["x"])).toBe(true);
});

test("says when in words", () => {
  const now = new Date(2026, 11, 22, 15, 0).getTime();
  expect(relativeTime(now - 5 * 60_000, now)).toBe("há 5 min");
  expect(relativeTime(new Date(2026, 11, 22, 9, 5).getTime(), now)).toBe("hoje às 09:05");
  expect(relativeTime(new Date(2026, 11, 21, 23, 5).getTime(), now)).toBe("ontem às 23:05");
});
