import { VARIABLE_WORDS, NUMBERING_WORDS } from "./wording";

/**
 * Text with pieces of information in it. On disk they are `{{file.name}}` (or
 * `{n}` in page numbers); on screen they are always chips with a name.
 */
export type TemplateSyntax = "template" | "numbering";

export type Segment = { type: "text"; value: string } | { type: "variable"; key: string };

const PATTERN: Record<TemplateSyntax, RegExp> = {
  template: /\{\{([^{}]*)\}\}/g,
  numbering: /\{(n|total)\}/g,
};

export function parseTemplate(text: string, syntax: TemplateSyntax = "template"): Segment[] {
  const segments: Segment[] = [];
  let end = 0;
  for (const match of text.matchAll(PATTERN[syntax])) {
    if (match.index > end) segments.push({ type: "text", value: text.slice(end, match.index) });
    segments.push({ type: "variable", key: match[1] });
    end = match.index + match[0].length;
  }
  if (end < text.length) segments.push({ type: "text", value: text.slice(end) });
  return segments;
}

export function writeVariable(key: string, syntax: TemplateSyntax = "template"): string {
  return syntax === "template" ? `{{${key}}}` : `{${key}}`;
}

export function writeTemplate(segments: readonly Segment[], syntax: TemplateSyntax = "template"): string {
  return segments.map((s) => (s.type === "text" ? s.value : writeVariable(s.key, syntax))).join("");
}

/** What a chip says. `stepTitle` finds the step an answer comes from. */
export function variableLabel(
  key: string,
  stepTitle: (id: string) => string | undefined = () => undefined,
  syntax: TemplateSyntax = "template",
): string {
  if (syntax === "numbering") return NUMBERING_WORDS[key] ?? "informação desconhecida";
  if (key.startsWith("step.")) {
    const title = stepTitle(key.slice("step.".length));
    return title ? `resposta de ${title}` : "resposta de um passo que não existe mais";
  }
  return VARIABLE_WORDS[key]?.label ?? "informação desconhecida";
}

export function isKnownVariable(
  key: string,
  stepTitle: (id: string) => string | undefined = () => undefined,
  syntax: TemplateSyntax = "template",
): boolean {
  if (syntax === "numbering") return Object.hasOwn(NUMBERING_WORDS, key);
  return key.startsWith("step.") ? stepTitle(key.slice(5)) !== undefined : Object.hasOwn(VARIABLE_WORDS, key);
}

/** The same text for places that cannot draw chips, such as labels read aloud. */
export function plainTemplate(
  text: string,
  stepTitle?: (id: string) => string | undefined,
  syntax: TemplateSyntax = "template",
): string {
  return parseTemplate(text, syntax)
    .map((s) => (s.type === "text" ? s.value : `[${variableLabel(s.key, stepTitle, syntax)}]`))
    .join("");
}
