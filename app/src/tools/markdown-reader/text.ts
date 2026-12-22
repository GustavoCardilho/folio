/** Lowercase without accents: "Introdução" and "introducao" compare equal. */
export function fold(text: string): string {
  return text.normalize("NFD").replace(/\p{M}/gu, "").toLowerCase();
}

/** Prefix of the ids given to headings, so a note cannot take over an id of the app. */
const HEADING_PREFIX = "s-";

/** The id for a heading, or for a link to one: `2. Métodos` → `s-2-metodos`. */
export function headingId(text: string): string {
  return HEADING_PREFIX + fold(text).replace(/[^\p{L}\p{N}]+/gu, "-").replace(/^-|-$/g, "");
}

/**
 * Takes a leading `# Title` out of the body: the page shows it above the
 * properties. A title with a footnote stays, since its definition is in the body.
 */
export function splitTitle(body: string): { title: string | null; body: string } {
  const match = /^(?:[ \t]*\r?\n)* {0,3}(# [^\r\n]*\S)[ \t]*(?:\r?\n|$)/.exec(body);
  if (!match || match[1].includes("[^")) return { title: null, body };
  return { title: match[1], body: body.slice(match[0].length) };
}
