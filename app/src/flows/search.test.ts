import { expect, test } from "bun:test";

import catalogueJson from "./dev/catalogue.json";
import { searchSteps } from "./search";
import type { StepSpec } from "./types";

const steps = catalogueJson as unknown as StepSpec[];
const find = (query: string) => searchSteps(steps, query).map((s) => s.kind);

test("steps are found without accents and by other words for them", () => {
  expect(find("aprovacao")).toEqual(["logic.approval"]);
  expect(find("juntar")[0]).toBe("logic.merge_all");
  expect(find("juntar")).toContain("pdf.merge");
  expect(find("resumo")).toContain("ai.ask");
  expect(find("  ")).toHaveLength(steps.length);
  expect(find("xyz")).toEqual([]);
});
