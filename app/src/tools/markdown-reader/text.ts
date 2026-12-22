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
