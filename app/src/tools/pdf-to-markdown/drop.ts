/** What Folio says about files dropped outside the converter, in its own voice. */

import { isNotePath } from "@/tools/markdown-reader/links";
import { isPdfPath } from "@/tools/pdf-tool/errors";

export { isNotePath };

interface DropMessage {
  text: string;
  /** Label of the button that takes the next step; `null` when there is none. */
  action: string | null;
}

export function dropMessage(pdfs: number, hasDestination: boolean): DropMessage {
  if (pdfs === 0) return { text: "Não achei nenhum PDF nem nota aí.", action: null };
  const found = pdfs === 1 ? "Recebi 1 PDF." : `Recebi ${pdfs.toLocaleString("pt-BR")} PDFs.`;
  const them = pdfs === 1 ? "o" : "os";
  if (hasDestination) {
    return {
      text: `${found} Quer que eu ${them} transforme em ${pdfs === 1 ? "nota" : "notas"}?`,
      action: "Converter",
    };
  }
  return {
    text:
      pdfs >= 2
        ? `${found} Você pode juntar em um só agora ou escolher onde guardar suas notas para converter.`
        : `${found} Antes de converter, escolha onde eu guardo suas notas.`,
    action: "Escolher onde guardar",
  };
}

export function mergeDropAction(pdfs: number): string | null {
  return pdfs >= 2 ? "Juntar em um só" : null;
}

export function noteDropMessage(notes: number): { text: string; action: string } {
  return notes === 1
    ? { text: "Isso é uma nota. Quer ler aqui?", action: "Ler" }
    : { text: `Recebi ${notes.toLocaleString("pt-BR")} notas. Quer ler a primeira?`, action: "Ler" };
}

/** Tools that work on one PDF at a time. */
const SINGLE_PDF_TOOLS: ReadonlySet<string> = new Set([
  "pdf-reader",
  "split-pdf",
  "protect-pdf",
  "unlock-pdf",
  "rotate-pdf",
  "organize-pdf",
  "watermark-pdf",
  "number-pages-pdf",
]);

export interface DropRoute {
  /** Files for the tool on screen. */
  files: string[];
  /** Files it does not take: Folio offers what to do with them. */
  rest: string[];
  /** It took only the first of several. */
  onlyFirst: boolean;
}

/**
 * Who gets files nobody claimed. A page claims its drops while it is mounted,
 * but for a moment after switching tools the old one is still leaving.
 */
export function routeDrop(toolId: string | null, paths: readonly string[]): DropRoute {
  const accepts =
    toolId === null
      ? () => false
      : SINGLE_PDF_TOOLS.has(toolId)
        ? isPdfPath
        : toolId === "merge-pdf"
          ? (path: string) => !isNotePath(path)
          : toolId === "markdown-reader"
            ? isNotePath
            : () => false;
  const taken = paths.filter(accepts);
  const rest = paths.filter((path) => !accepts(path));
  if (toolId === "merge-pdf" || taken.length <= 1) return { files: taken, rest, onlyFirst: false };
  return { files: taken.slice(0, 1), rest, onlyFirst: true };
}

/** One drop, one message, whatever it brought. */
export function notesAlongside(notes: number): string {
  return notes === 1 ? "Também veio uma nota." : `Também vieram ${notes.toLocaleString("pt-BR")} notas.`;
}
