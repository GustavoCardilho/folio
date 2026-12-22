import type { StepSpec } from "./types";
import { GROUP_WORDS, stepWords } from "./wording";

const plain = (text: string): string =>
  text
    .normalize("NFD")
    .replace(/[\u0300-\u036f]/g, "")
    .toLowerCase();

/** Steps with every word of the query, wherever they are said; titles first. */
export function searchSteps(steps: readonly StepSpec[], query: string): StepSpec[] {
  const wanted = plain(query).split(/\s+/).filter(Boolean);
  if (wanted.length === 0) return [...steps];
  return steps
    .map((step) => {
      const words = stepWords(step.kind);
      const title = plain(words.title);
      const all = plain([words.title, words.hint, words.search ?? "", GROUP_WORDS[step.group].title].join(" "));
      if (!wanted.every((word) => all.includes(word))) return null;
      return { step, score: wanted.filter((word) => title.includes(word)).length };
    })
    .filter((hit) => hit !== null)
    .sort((a, b) => b.score - a.score)
    .map((hit) => hit.step);
}
