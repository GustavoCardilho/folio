import type { FileProgressStatus } from "@/types";
import type { BatchOutcome } from "./batch";

/** Everything the converter says, in Folio's voice (Brazilian Portuguese). */
export const copy = {
  title: "PDF → Markdown",
  description: "Solte seus PDFs e eu transformo cada um numa nota Markdown editável.",

  destinationLabel: "Destino",
  destinationHint: "Pressione Enter para salvar a subpasta",
  changeDestination: "Alterar",

  emptyTitle: "Onde eu guardo suas notas?",
  emptyText:
    "Escolha uma pasta para as notas. Pode ser seu cofre do Obsidian ou qualquer outra pasta do computador.",
  emptySubfolderLabel: "Subpasta",
  emptySubfolderHint: "As notas vão para <pasta>/<subpasta>/.",
  emptyButton: "Escolher pasta",
  configHint: "Fica salvo em ~/.config/folio/config.toml",

  dropIdle: "Arraste seus PDFs para cá",
  dropActive: "Pode soltar!",
  dropSubtitle: "Só PDFs digitais (não escaneados). Converto dois por vez.",
  chooseFiles: "Escolher arquivos",

  optionsLabel: "Opções",
  options: {
    keepAlignment: {
      label: "Manter alinhamento",
      hint: "Guarda texto centralizado e à direita com HTML.",
    },
    noImages: { label: "Pular imagens", hint: "Só o texto, sem extrair figuras." },
    overwrite: {
      label: "Sobrescrever existentes",
      hint: "Refaz notas que já existem no destino.",
    },
  },

  queueTitle: "Fila",
  clearFinished: "Limpar concluídos",
  openInObsidian: "Abrir no Obsidian",
  retry: "Tentar de novo",
  skippedHint: "A nota já existia",
  warningsLabel: "Avisos",

  status: {
    queued: "Na fila",
    converting: "Convertendo",
    written: "Pronto",
    skipped: "Já existia",
    error: "Erro",
  } satisfies Record<FileProgressStatus, string>,

  fileCount(count: number): string {
    return count === 1 ? "1 arquivo" : `${count} arquivos`;
  },
  activeCount(count: number): string {
    return count === 1 ? "1 em andamento" : `${count} em andamento`;
  },
  figureCount(count: number): string {
    return count === 1 ? "1 figura" : `${count} figuras`;
  },

  ignoredNonPdf(count: number): string {
    return count === 1
      ? "Deixei 1 arquivo de fora: eu só leio PDFs."
      : `Deixei ${count} arquivos de fora: eu só leio PDFs.`;
  },
  noPdf: "Hmm, não achei nenhum PDF aí. Por enquanto eu só leio PDFs 📄",
  convertError: "Não consegui começar a conversão.",
  openError: "Não consegui abrir no Obsidian.",
  pickError: "Não consegui abrir a janela de arquivos.",
  destinationSaved(path: string): string {
    return `Combinado! Suas notas vão para ${path}.`;
  },
} as const;

export type BatchTone = "celebrate" | "success" | "warning" | "info" | "error";

/** What Folio says when a batch settles, and in which tone. */
export function batchMessage(outcome: BatchOutcome): { tone: BatchTone; text: string } {
  const { written, skipped, errors } = outcome;
  const total = written + skipped + errors;

  if (errors === 0 && skipped === 0) {
    return {
      tone: "celebrate",
      text: written === 1 ? "Pronto! Seu PDF virou nota ✨" : `Pronto! ${written} PDFs viraram notas ✨`,
    };
  }
  if (errors === total) {
    return {
      tone: "error",
      text:
        errors === 1
          ? "Não consegui converter esse PDF. O motivo está aqui embaixo."
          : `Não consegui converter nenhum dos ${errors} PDFs.`,
    };
  }
  if (skipped === total) {
    return {
      tone: "info",
      text:
        skipped === 1
          ? "Essa nota já existia, então deixei como estava. Ligue “Sobrescrever existentes” para refazer."
          : `Essas ${skipped} notas já existiam, então deixei como estavam. Ligue “Sobrescrever existentes” para refazer.`,
    };
  }

  const parts: string[] = [];
  if (written > 0) parts.push(written === 1 ? "1 virou nota" : `${written} viraram notas`);
  if (skipped > 0) parts.push(skipped === 1 ? "1 já existia" : `${skipped} já existiam`);
  if (errors > 0) parts.push(errors === 1 ? "1 deu erro" : `${errors} deram erro`);
  const list = parts.length > 1 ? `${parts.slice(0, -1).join(", ")} e ${parts.at(-1)}` : parts[0];

  return {
    tone: errors > 0 ? "warning" : "success",
    text: `Terminei! ${list}.${errors > 0 ? " Dá uma olhada na fila." : ""}`,
  };
}
