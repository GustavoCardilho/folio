import { describe, expect, test } from "bun:test";
import { readFileSync } from "node:fs";
import { join } from "node:path";

import type { Flow, FlowDetails, FlowNode } from "@/flows/api";
import {
  blankRule,
  flowFromRule,
  JOB_WORDS,
  missingInRule,
  problemInWords,
  readableInstruction,
  RULE_EXAMPLES,
  ruleFromFlow,
  ruleSentence,
  splitRules,
  storedInstruction,
  suggestedName,
  whenPhrase,
  type Rule,
  type RuleWhen,
} from "./rules";

const node = (id: string, kind: string, params: Record<string, unknown> = {}): FlowNode => ({
  id,
  kind,
  params,
  position: { x: 7, y: 9 },
  onError: "stop",
  retries: 0,
  keep: false,
});

const flow = (patch: Partial<Flow> = {}): Flow => ({
  v: 1,
  id: "f1",
  name: "Resumir",
  enabled: true,
  createdBy: "user",
  nodes: [
    node("t", "trigger.event", { tools: ["convert"], outcome: "done", nameContains: "" }),
    node("a", "ai.ask", { instruction: "Resuma {{file.name}}", agent: "claude", mode: "each" }),
  ],
  edges: [{ from: "t", output: "main", to: "a" }],
  ...patch,
});

const details = (f: Flow): FlowDetails => ({ flow: f, problems: [], disabledReason: null, lastRun: null });
const WHENS: RuleWhen[] = [
  { kind: "event", tools: ["merge", "split"], outcome: "failed", nameContains: "aula" },
  { kind: "folder", path: "/home/ana/Downloads" },
  { kind: "folder", path: "C:\\Users\\Ana\\Downloads" },
  { kind: "daily", at: "07:30" },
  { kind: "manual" },
];

describe("a rule and its flow", () => {
  test("reads the sentence out of a flow", () => {
    expect(ruleFromFlow(flow())).toEqual({
      id: "f1",
      name: "Resumir",
      enabled: true,
      createdBy: "user",
      when: { kind: "event", tools: ["convert"], outcome: "done", nameContains: "" },
      agent: "claude",
      instruction: "Resuma [nome do arquivo]",
      mode: "each",
    });
  });

  test("goes to a flow and back unchanged, for every way to start", () => {
    for (const when of WHENS) {
      const rule: Rule = { ...blankRule(), id: "x", name: "Regra", instruction: "Olhe [data]", agent: "codex", when };
      expect(ruleFromFlow(flowFromRule(rule))).toEqual(rule);
    }
  });

  test("saving without changes keeps everything the sentence does not show", () => {
    const base = flow({ outputFolder: "/notas", maxAiCalls: 9, createdBy: "chat" });
    base.nodes[0].name = "Quando converter";
    base.nodes[1] = { ...base.nodes[1], retries: 3, keep: true, onError: "continue" };
    expect(flowFromRule(ruleFromFlow(base)!, base)).toEqual(base);
  });

  test("changing how it starts drops the old settings and name of the start", () => {
    const base = flow();
    base.nodes[0].name = "Quando converter";
    const next = flowFromRule({ ...ruleFromFlow(base)!, when: { kind: "daily", at: "08:00" } }, base);
    expect(next.nodes[0]).toEqual({ ...node("t", "trigger.daily", { at: "08:00" }) });
  });

  test("a new rule is off and gets a name from what it asks", () => {
    const made = flowFromRule({ ...blankRule(), enabled: true, instruction: "Resuma a nota. Seja breve." });
    expect(made).toMatchObject({ id: "", enabled: false, createdBy: "user", name: "Resuma a nota" });
  });

  test("other shapes are counted, not listed", () => {
    const save = node("s", "output.save_note", { title: "x" });
    const others = [
      flow({ nodes: [...flow().nodes, save], edges: [...flow().edges, { from: "a", output: "main", to: "s" }] }),
      flow({ nodes: [flow().nodes[0], node("a", "ai.decide", {})] }),
      flow({ nodes: [flow().nodes[0], node("a", "pdf.rotate", {})] }),
      flow({ nodes: [node("t", "trigger.mail"), flow().nodes[1]] }),
      flow({ edges: [] }),
      flow({ edges: [{ from: "a", output: "main", to: "t" }] }),
      flow({ nodes: [], edges: [] }),
    ];
    const split = splitRules([flow(), ...others].map(details));
    expect(split.rules.map((r) => r.rule.id)).toEqual(["f1"]);
    expect(split.others).toBe(others.length);
  });
});

describe("words", () => {
  test("instructions show names, never codes", () => {
    expect(readableInstruction("{{ file.stem }} em {{date}}, {{step.x}}")).toBe(
      "[nome sem o final] em [data], {{step.x}}",
    );
    expect(storedInstruction("[nome sem o final] e [outra coisa]")).toBe("{{file.stem}} e [outra coisa]");
  });

  test("the start reads as a sentence", () => {
    const say = (when: RuleWhen) => Object.values(whenPhrase(when)).join(" ");
    expect(WHENS.map(say)).toEqual([
      "Quando uma mesclagem falhar ou uma divisão falhar com “aula” no nome",
      "Quando um PDF chegar em Downloads",
      "Quando um PDF chegar em Downloads",
      "Todo dia às 07:30",
      "Quando eu pedir",
    ]);
    expect(say({ kind: "event", tools: [], outcome: "done", nameContains: "" })).toBe("Quando qualquer tarefa terminar");
  });

  test("the whole rule reads as a sentence", () => {
    expect(ruleSentence(ruleFromFlow(flow())!)).toBe(
      "Quando uma nota ficar pronta → peça a Claude: Resuma [nome do arquivo]",
    );
  });

  test("every job of the catalogue has words", () => {
    const source = readFileSync(join(import.meta.dir, "../../../crates/folio-flow/src/catalogue.rs"), "utf8");
    const list = /EVENT_TOOLS: &\[&str\] = &\[([^\]]+)\]/.exec(source)![1];
    expect(Object.keys(JOB_WORDS).sort()).toEqual([...list.matchAll(/"(\w+)"/g)].map((m) => m[1]).sort());
  });

  test("names stay short", () => {
    expect(suggestedName(blankRule())).toBe("Nova regra");
    expect(suggestedName({ ...blankRule(), instruction: "a".repeat(200) }).length).toBe(48);
  });
});

test("says what is missing next to its field", () => {
  expect(missingInRule(blankRule())).toEqual({ instruction: "Escreva o que a IA deve fazer." });
  const bad = (when: RuleWhen) => missingInRule({ ...blankRule(), instruction: "x", when }).when;
  expect(bad({ kind: "folder", path: "" })).toBeTruthy();
  expect(bad({ kind: "daily", at: "25:00" })).toBeTruthy();
  expect(bad({ kind: "daily", at: "23:59" })).toBeUndefined();
});

test("the ready examples are complete rules that read as they were written", () => {
  expect(RULE_EXAMPLES).toHaveLength(3);
  for (const { rule } of RULE_EXAMPLES) {
    expect(missingInRule(rule)).toEqual({});
    expect(ruleFromFlow(flowFromRule(rule))).toEqual(rule);
  }
});

test("problems go to the field they are about, with no code in sight", () => {
  const at = (code: string, field?: string) => problemInWords({ code, field });
  expect(at("missing_required_param", "path").field).toBe("when");
  expect(at("param_too_long", "instruction").field).toBe("instruction");
  expect(at("invalid_template", "instruction").text).toContain("chaves");
  expect(at("flow_name_too_long").field).toBe("name");
  expect(at("brand_new")).toEqual({ field: null, text: "Falta ajustar alguma coisa nesta regra." });
});
