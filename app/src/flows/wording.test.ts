import { describe, expect, test } from "bun:test";
import { readFileSync, readdirSync } from "node:fs";
import { join } from "node:path";

import catalogueJson from "./dev/catalogue.json";
import templatesJson from "./dev/templates.json";
import { indexCatalogue, newNode, outputPorts } from "./graph";
import type { StepSpec } from "./types";
import * as words from "./wording";

const steps = catalogueJson as unknown as StepSpec[];
const crate = join(import.meta.dir, "../../../crates/folio-flow");
const source = (name: string) => readFileSync(join(crate, "src", name), "utf8");

describe("the catalogue copy used in tests and in the browser", () => {
  test("has the same steps as the Rust source", () => {
    const kinds = [...source("catalogue.rs").matchAll(/^ {8}kind: "([a-z_.]+)",$/gm)].map((m) => m[1]);
    expect(steps.map((s) => s.kind)).toEqual(kinds);
  });

  test("has the same settings as the Rust source", () => {
    const names = new Set([...source("catalogue.rs").matchAll(/^ +name: "(\w+)",$/gm)].map((m) => m[1]));
    expect(new Set(steps.flatMap((s) => s.params.map((p) => p.name)))).toEqual(names);
  });

  test("has the same templates as the crate", () => {
    const dir = join(crate, "templates");
    const files = readdirSync(dir).filter((f) => f.endsWith(".json"));
    expect(templatesJson.map((t) => `${t.slug}.json`).sort()).toEqual(files.sort());
    for (const { slug, flow } of templatesJson) {
      expect(flow as unknown).toEqual(JSON.parse(readFileSync(join(dir, `${slug}.json`), "utf8")));
    }
  });
});

describe("wording", () => {
  test("covers every step, setting, option and way out", () => {
    const missing: string[] = [];
    for (const step of steps) {
      const w = words.STEP_WORDS[step.kind];
      if (!w?.title || !w.hint) {
        missing.push(step.kind);
        continue;
      }
      for (const param of step.params) {
        const p = w.params[param.name];
        if (!p?.label) missing.push(`${step.kind}.${param.name}`);
        for (const value of param.enumValues ?? []) {
          if (!p?.options?.[value]) missing.push(`${step.kind}.${param.name}=${value}`);
        }
      }
      const ports = step.outputs.mode === "fixed" ? step.outputs.ports.map((p) => p.id) : [step.outputs.fallback_id];
      for (const port of ports) if (!w.outputs[port]) missing.push(`${step.kind}:${port}`);
    }
    expect(missing).toEqual([]);
  });

  test("has nothing for steps or settings that no longer exist", () => {
    const known = new Map(steps.map((s) => [s.kind, s.params.map((p) => p.name).sort()]));
    for (const [kind, w] of Object.entries(words.STEP_WORDS)) {
      expect(Object.keys(w.params).sort()).toEqual(known.get(kind)!);
    }
  });

  test("covers every problem code", () => {
    const body = source("validate.rs").match(/pub enum ProblemCode \{([^}]*)\}/)![1];
    const codes = [...body.matchAll(/^\s*([A-Z]\w+),$/gm)].map((m) =>
      m[1].replace(/(?!^)([A-Z])/g, "_$1").toLowerCase(),
    );
    expect(codes.length).toBeGreaterThan(40);
    expect(Object.keys(words.PROBLEM_WORDS).sort()).toEqual(codes.sort());
  });

  test("covers every piece of information a text can hold", () => {
    const body = source("template.rs").match(/BUILTIN_TEMPLATE_VARS: &\[&str\] = &\[([^\]]*)\]/)![1];
    const vars = [...body.matchAll(/"([^"]+)"/g)].map((m) => m[1]);
    expect(Object.keys(words.VARIABLE_WORDS).sort()).toEqual(vars.sort());
  });

  test("covers every template", () => {
    for (const { slug } of templatesJson) expect(words.TEMPLATE_WORDS[slug]?.title).toBeTruthy();
  });

  test("describes a new step without raw values", () => {
    const catalogue = indexCatalogue(steps);
    for (const step of steps) {
      const node = newNode(step, "a", { x: 0, y: 0 });
      const sentence = words.stepWords(step.kind).sentence(node.params);
      expect(sentence.length).toBeGreaterThan(5);
      expect(sentence).not.toMatch(/undefined|null|\bmain\b|_|\{n\}/);
      for (const port of outputPorts(catalogue, node)) {
        expect(words.outputLabel(node, port)).not.toBe(port.id);
      }
    }
  });

  test("never speaks like a programmer", () => {
    const said: string[] = [];
    const collect = (value: unknown) => {
      if (typeof value === "string") said.push(value);
      else if (typeof value === "object" && value !== null) Object.values(value).forEach(collect);
    };
    collect({ ...words });
    expect(said.length).toBeGreaterThan(200);
    for (const line of said) expect(line).not.toMatch(/\bnós?\b|json|trigger|gatilho|\bnull\b/i);
  });
});

describe("sentences", () => {
  const say = (kind: string, params: object) => words.stepWords(kind).sentence(params as never);
  test("use the real settings", () => {
    expect(say("pdf.split", { mode: "every", every: 10 })).toBe("Dividir a cada 10 páginas");
    expect(say("pdf.split", { mode: "every", every: 1 })).toBe("Dividir a cada página");
    expect(say("pdf.number_pages", { format: "{n} de {total}", startAt: 3, position: "bottom-right" })).toBe(
      "Escrever “3 de 10” embaixo, à direita",
    );
    expect(say("logic.if", { field: "pages", op: "gt", value: "20" })).toBe("Se o número de páginas é maior que 20");
    expect(say("logic.if", { field: "size", op: "gt", value: "5000000" })).toBe("Se o tamanho é maior que 5 MB");
    expect(say("trigger.folder", { path: "C:\\Users\\Ana\\Downloads" })).toBe("Quando um PDF chegar em Downloads");
    expect(say("trigger.event", { tools: ["convert"], outcome: "done" })).toBe("Quando uma nota ficar pronta");
  });
  test("never cut a piece of information in half", () => {
    const sentence = say("output.notify", { message: `${"a".repeat(75)} {{file.name}} fim` });
    expect(sentence).not.toContain("{{");
  });
});
