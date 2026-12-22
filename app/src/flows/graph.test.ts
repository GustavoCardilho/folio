import { describe, expect, test } from "bun:test";

import catalogueJson from "./dev/catalogue.json";
import templatesJson from "./dev/templates.json";
import { nodeHeight, NODE_WIDTH } from "./geometry";
import * as g from "./graph";
import { needsTidying, tidyPositions } from "./layout";
import type { Flow, FlowNode, StepSpec } from "./types";

const catalogue = g.indexCatalogue(catalogueJson as unknown as StepSpec[]);
const template = (slug: string) => templatesJson.find((t) => t.slug === slug)!.flow as unknown as Flow;
const spec = (kind: string) => catalogue.get(kind)!;
const kinds = (steps: StepSpec[]) => steps.map((s) => s.kind);

function build(...steps: [string, string][]): Flow {
  const nodes = steps.map(([id, kind], i) => g.newNode(spec(kind), id, { x: i * 308, y: 0 }));
  return { ...g.emptyFlow(catalogue, "f", "F"), nodes, edges: [] };
}
const edge = (from: string, to: string, output = "main") => ({ from, output, to });

function overlapping(flow: Flow): string[] {
  const hits: string[] = [];
  const box = (n: FlowNode) => ({ ...n.position, h: nodeHeight(catalogue, n) });
  flow.nodes.forEach((a, i) =>
    flow.nodes.slice(i + 1).forEach((b) => {
      const [p, q] = [box(a), box(b)];
      if (Math.abs(p.x - q.x) < NODE_WIDTH && p.y < q.y + q.h && q.y < p.y + p.h) hits.push(`${a.id}/${b.id}`);
    }),
  );
  return hits;
}

describe("what connects", () => {
  test("a note cannot go where a PDF is needed, and says why", () => {
    const flow = { ...build(["t", "trigger.folder"], ["c", "pdf.convert"], ["m", "pdf.merge"]), edges: [edge("t", "c")] };
    expect(g.refuseConnection(catalogue, flow, edge("c", "m"))).toEqual({
      code: "incompatible",
      produced: ["note"],
      accepted: ["pdf"],
    });
    expect(g.refuseConnection(catalogue, flow, edge("t", "m"))).toBeNull();
  });

  test("refuses loops, repeats, itself, the start and missing ways out", () => {
    const flow = {
      ...build(["t", "trigger.manual"], ["a", "logic.merge_all"], ["b", "logic.merge_all"]),
      edges: [edge("t", "a"), edge("a", "b")],
    };
    const code = (e: ReturnType<typeof edge>) => g.refuseConnection(catalogue, flow, e)?.code;
    expect(code(edge("b", "a"))).toBe("cycle");
    expect(code(edge("a", "b"))).toBe("duplicate");
    expect(code(edge("a", "a"))).toBe("self_loop");
    expect(code(edge("a", "t"))).toBe("target_is_trigger");
    expect(code(edge("a", "b", "error"))).toBe("missing");
    expect(code(edge("a", "x"))).toBe("missing");
  });

  test("items passed through keep their kind, across several steps", () => {
    const flow = {
      ...build(["t", "trigger.folder"], ["c", "pdf.convert"], ["a", "logic.approval"], ["n", "output.notify"]),
      edges: [edge("t", "c"), edge("c", "a"), edge("a", "n", "approved")],
    };
    expect(g.incomingKinds(catalogue, flow).get("n")).toEqual(["note"]);
  });

  test("a check of the type narrows each side", () => {
    let flow = build(["t", "trigger.manual"], ["i", "logic.if"]);
    flow = g.connect(flow, edge("t", "i"));
    flow = g.setParam(catalogue, flow, "i", "field", "type");
    const ports = g.portsOf(catalogue, flow, "i");
    expect(ports.map((p) => p.produces)).toEqual([["pdf"], ["note", "text"]]);
  });

  test("every line of the templates is accepted", () => {
    for (const { slug } of templatesJson) {
      const flow = template(slug);
      for (const e of flow.edges) {
        const without = { ...flow, edges: flow.edges.filter((o) => o !== e) };
        expect(g.refuseConnection(catalogue, without, e)).toBeNull();
      }
    }
  });
});

describe("what fits", () => {
  const flow = { ...build(["t", "trigger.folder"], ["c", "pdf.convert"], ["n", "output.notify"]), edges: [edge("t", "c")] };
  test("after a note: no PDF steps and no start", () => {
    const fits = kinds(g.stepsThatFit(catalogue, flow, "c", "main"));
    expect(fits.some((k) => k.startsWith("pdf.") || k.startsWith("trigger."))).toBe(false);
    expect(fits).toContain("ai.ask");
  });
  test("in the middle of a line: only what leads on", () => {
    const fits = kinds(g.stepsThatFit(catalogue, flow, "t", "main", "c"));
    expect(fits).toContain("pdf.rotate");
    expect(fits).not.toContain("pdf.convert");
    expect(fits).not.toContain("pdf.extract_text");
  });
});

describe("edits", () => {
  test("a step added after another is connected, to its right, over nothing", () => {
    let flow = build(["t", "trigger.manual"]);
    let from = "t";
    for (let i = 0; i < 5; i += 1) {
      const added = g.addStepAfter(catalogue, flow, spec("ai.decide"), from, from === "t" ? "main" : "unknown");
      flow = added.flow;
      from = added.id;
    }
    for (const out of ["resposta_1", "resposta_2"]) {
      flow = g.addStepAfter(catalogue, flow, spec("output.notify"), "decide", out).flow;
    }
    expect(flow.edges).toHaveLength(7);
    expect(new Set(flow.nodes.map((n) => n.id)).size).toBe(8);
    expect(overlapping(flow)).toEqual([]);
    for (const e of flow.edges) {
      const [a, b] = [e.from, e.to].map((id) => flow.nodes.find((n) => n.id === id)!);
      expect(b.position.x).toBeGreaterThan(a.position.x + NODE_WIDTH);
    }
  });

  test("a step put in a line takes its place and pushes the rest aside", () => {
    const before = template("downloads-triage");
    const { flow, id } = g.insertStep(catalogue, before, spec("pdf.rotate"), edge("trigger", "classify"));
    expect(flow.edges.slice(0, 2)).toEqual([edge("trigger", id), edge(id, "classify")]);
    expect(flow.edges).toHaveLength(before.edges.length + 1);
    expect(overlapping(flow)).toEqual([]);
    expect(before.nodes).toHaveLength(8);
  });

  test("removing a middle step joins its neighbours only when they fit", () => {
    const flow = {
      ...build(["t", "trigger.folder"], ["r", "pdf.rotate"], ["c", "pdf.convert"], ["n", "output.save_note"]),
      edges: [edge("t", "r"), edge("r", "c"), edge("c", "n")],
    };
    expect(g.removeSteps(catalogue, flow, ["r"]).edges).toEqual([edge("c", "n"), edge("t", "c")]);
    const textFlow = {
      ...build(["t", "trigger.folder"], ["c", "pdf.convert"], ["x", "pdf.extract_text"], ["m", "pdf.merge"]),
      edges: [edge("t", "c"), edge("c", "m")],
    };
    expect(g.removeSteps(catalogue, textFlow, ["c"]).edges).toEqual([edge("t", "m")]);
    expect(g.removeSteps(catalogue, template("prepare-for-sharing"), ["approve"]).edges).toHaveLength(2);
  });

  test("taking an answer or the error way out away takes its lines", () => {
    let flow = template("downloads-triage");
    flow = g.setParam(catalogue, flow, "classify", "choices", [{ id: "article", label: "Artigo" }]);
    expect(flow.edges.some((e) => e.output === "invoice")).toBe(false);
    flow = g.patchStep(flow, "classify", { onError: "branch" });
    flow = g.connect(flow, edge("classify", "notify_done", "error"));
    expect(g.patchStep(flow, "classify", { onError: "stop" }).edges.some((e) => e.output === "error")).toBe(false);
  });

  test("looking at something else in Se resets the comparison", () => {
    const flow = g.setParam(catalogue, build(["i", "logic.if"]), "i", "field", "pages");
    expect(flow.nodes[0].params).toEqual({ field: "pages", op: "gt", value: "" });
  });

  test("copies keep their lines, get new names and leave the start", () => {
    const flow = template("explain-failure");
    const clip = g.copySteps(catalogue, flow, new Set(flow.nodes.map((n) => n.id)));
    const { flow: pasted, ids } = g.pasteSteps(flow, clip);
    expect(ids).toEqual(["ask_explain_2", "notify_2"]);
    expect(pasted.edges.at(-1)).toEqual(edge("ask_explain_2", "notify_2"));
    expect(pasted.nodes.at(-1)!.params.message).toBe("{{step.ask_explain_2}}");
  });

  test("ids are safe for the engine", () => {
    expect(g.uniqueId("Não é nota!", [])).toBe("nao_e_nota");
    expect(g.uniqueId("error", [])).toBe("error_2");
    expect(g.uniqueId("CON", [])).toBe("con_2");
    expect(g.uniqueId("???", ["passo"])).toBe("passo_2");
  });

  test("reading order follows a branch to its end and survives a loop", () => {
    const order = g.readingOrder(catalogue, template("downloads-triage")).map((n) => n.id);
    expect(order).toEqual([
      "trigger",
      "classify",
      "convert_article",
      "summarize_article",
      "save_summary",
      "number_invoice",
      "save_invoice",
      "notify_done",
    ]);
    const loop = { ...build(["a", "logic.merge_all"], ["b", "logic.merge_all"]), edges: [edge("a", "b"), edge("b", "a")] };
    expect(g.readingOrder(catalogue, loop)).toHaveLength(2);
  });
});

describe("a step picked from the list", () => {
  const flow = template("prepare-for-sharing");
  const best = (kind: string, selected?: string) => g.bestSource(catalogue, flow, spec(kind), selected);
  test("goes after the selected step, else after the last loose end that fits", () => {
    expect(best("output.save_copy", "watermark")).toEqual({ from: "watermark", output: "main" });
    expect(best("output.save_copy")?.from).toMatch(/^notify_/);
    expect(g.bestSource(catalogue, build(["c", "pdf.convert"]), spec("pdf.merge"))).toBeNull();
  });
  test("a new start takes the place of the old one", () => {
    const { flow: next, id } = g.setStart(catalogue, flow, spec("trigger.folder"));
    expect(id).toBe("trigger");
    expect(next.nodes[0]).toMatchObject({ kind: "trigger.folder", position: flow.nodes[0].position });
    expect(next.edges).toBe(flow.edges);
  });
  test("only answers that already came can be used in a text", () => {
    const flow = template("downloads-triage");
    expect(g.answersBefore(catalogue, flow, "save_summary").map((n) => n.id)).toEqual(["classify", "summarize_article"]);
    expect(g.answersBefore(catalogue, flow, "classify")).toEqual([]);
  });
});

describe("tidying up", () => {
  test("leaves no step over another and keeps the start still", () => {
    for (const { slug } of templatesJson) {
      const flow = template(slug);
      const tidy = g.moveSteps(flow, tidyPositions(catalogue, flow));
      expect(overlapping(tidy)).toEqual([]);
      expect(tidy.nodes[0].position).toEqual(flow.nodes[0].position);
      for (const e of flow.edges) {
        const at = (id: string) => tidy.nodes.find((n) => n.id === id)!.position.x;
        expect(at(e.to)).toBeGreaterThan(at(e.from));
      }
    }
  });
  test("branches stack in the order of the ways out", () => {
    const tidy = tidyPositions(catalogue, template("downloads-triage"));
    expect(tidy.get("convert_article")!.y).toBeLessThan(tidy.get("number_invoice")!.y);
  });
  test("notices a flow with every step in one place", () => {
    const flow = template("split-large-pdfs");
    expect(needsTidying(flow)).toBe(false);
    expect(needsTidying({ ...flow, nodes: flow.nodes.map((n) => ({ ...n, position: { x: 0, y: 0 } })) })).toBe(true);
  });
});
