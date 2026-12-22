import { describe, expect, test } from "bun:test";

import type { FlowRun } from "@/flows/api";
import {
  errorInWords,
  filesInWords,
  followTest,
  formatWhen,
  isTestRunning,
  refusalInWords,
  startTest,
  summarizeRun,
} from "./runs";

const run = (patch: Partial<FlowRun> = {}): FlowRun => ({
  runId: "r1",
  flowId: "f1",
  origin: "automation",
  status: "succeeded",
  startedAtMs: 1000,
  aiCalls: 1,
  steps: {},
  savedFiles: [],
  trigger: { kind: "event", tool: "convert", outcome: "done", files: ["/n/a.md"] },
  answers: {},
  ...patch,
});

describe("a run", () => {
  test("shows the answer, its session and the files made", () => {
    const summary = summarizeRun(
      run({
        savedFiles: ["/d/resumo.md", "C:\\d\\b.pdf", "/d/figura.png"],
        answers: {
          one: { agent: "claude", text: "  " },
          two: { agent: "codex", sessionId: "s", text: " Pronto. \n" },
        },
      }),
    );
    expect(summary).toMatchObject({
      status: "Deu certo",
      tone: "success",
      why: "Terminou: Converter em nota",
      files: ["/n/a.md"],
      answer: { text: "Pronto.", agent: "codex", sessionId: "s" },
      error: null,
    });
    expect(summary.made).toEqual([
      { path: "/d/resumo.md", name: "resumo.md", kind: "note" },
      { path: "C:\\d\\b.pdf", name: "b.pdf", kind: "pdf" },
    ]);
  });

  test("says why it failed, from the run or from its step", () => {
    expect(summarizeRun(run({ status: "failed", error: "AI error: limit: 5h" })).error).toContain("limite de uso");
    expect(summarizeRun(run({ status: "failed", error: "AI error: limit: 5h" }), "codex").error).toStartWith("Codex");
    const step = {
      nodeId: "ask", status: "failed" as const, inputs: [], outputs: {}, errorCount: 1,
      error: "AI error: signed_out: x", retriesUsed: 0,
    };
    expect(summarizeRun(run({ status: "failed", steps: { ask: step } })).error).toContain("sem login");
    expect(summarizeRun(run({ status: "interrupted" })).error).toContain("fechou");
    expect(summarizeRun(run({ status: "cancelled", error: "cancelled" })).error).toBeNull();
  });
});

test("no error shows its code or its English", () => {
  const raws = [
    "AI error: signed_out: Please run /login", "AI error: not_installed: x", "AI error: no_agent: no AI agent is ready",
    "AI error: limit: x", "AI error: model: x", "AI error: timeout: x", "AI error: denied: Claude", "AI error: empty_answer: ask",
    "AI error: brand_new: x", "file access error: missing: /a.pdf", "file access error: write_failed: x", "no_destination",
    "invalid_flow: x", "internal", "wrong password", "password not provided", "AI call limit reached (50 calls per run)",
    "step 'ask' received 3000 items (limit 2000)", "",
  ];
  for (const raw of raws) {
    const words = errorInWords(raw, "Claude");
    expect(words).toMatch(/^[A-ZÉÀ].*\.$/);
    expect(words).not.toMatch(/_|error|password|ask|prompt/);
  }
  expect(errorInWords(raws[9])).toContain("Não achei mais");
});

test("a refused command says what to do, and keeps strange details apart", () => {
  expect(refusalInWords({ code: "other_window", detail: null })).toEqual({
    text: expect.stringContaining("outra janela"),
  });
  expect(refusalInWords(new Error("boom"))).toEqual({ text: expect.stringContaining("Tente de novo"), detail: "boom" });
  expect(refusalInWords("boom").detail).toBe("boom");
});

test("dates are relative while that helps", () => {
  const now = new Date(2026, 11, 22, 15, 0).getTime();
  const at = (...args: [number, number, number, number, number]) => formatWhen(new Date(...args).getTime(), now);
  expect(at(2026, 11, 22, 15, 0)).toBe("agora");
  expect(at(2026, 11, 22, 14, 48)).toBe("há 12 min");
  expect(at(2026, 11, 22, 9, 5)).toBe("hoje, 09:05");
  expect(at(2026, 11, 21, 9, 5)).toBe("ontem, 09:05");
  expect(at(2026, 11, 3, 9, 5)).toBe("3 de dez, 09:05");
});

test("counts files after the first", () => {
  expect([[], ["/a/b.pdf"], ["/a/b.pdf", "/c.pdf", "/d.pdf"]].map(filesInWords)).toEqual(["", "b.pdf", "b.pdf e mais 2"]);
});

describe("a test", () => {
  const started = startTest({ runId: "t1", folder: "/tmp/t" }, "/a/artigo.pdf");
  const item = { name: "artigo.pdf", kind: "text" as const, source: "artigo.pdf", textPreview: "Um resumo" };

  test("goes from the line to its result", () => {
    let state = followTest(started, { type: "run_started", run_id: "t1", flow_id: "f", at_ms: 1 });
    expect(state.status).toBe("working");
    state = followTest(state, { type: "step_done", run_id: "t1", node_id: "ask", inputs: [], outputs: { main: [item] }, error_count: 0 });
    state = followTest(state, {
      type: "run_finished", run_id: "t1", flow_id: "f", status: "succeeded", at_ms: 2, saved_files: ["/tmp/t/x.pdf"], error: null,
    });
    expect(state).toMatchObject({ status: "done", answer: "Um resumo", fileName: "artigo.pdf" });
    expect(state.made.map((m) => m.name)).toEqual(["x.pdf"]);
    expect(isTestRunning(state)).toBe(false);
  });

  test("ignores other runs and tells a failure", () => {
    expect(followTest(started, { type: "run_started", run_id: "zz", flow_id: "f", at_ms: 1 })).toBe(started);
    const failed = followTest(started, {
      type: "run_finished", run_id: "t1", flow_id: "f", status: "failed", at_ms: 2, saved_files: [], error: "AI error: limit: x",
    }, "Claude");
    expect(failed).toMatchObject({ status: "failed", error: expect.stringContaining("Claude chegou ao limite") });
    expect(followTest(started, { type: "run_dropped", run_id: "t1", flow_id: "f" }).status).toBe("stopped");
  });
});
