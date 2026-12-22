/** What Folio says about files dropped outside the converter, in its own voice. */

export { isNotePath } from "@/tools/markdown-reader/links";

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
