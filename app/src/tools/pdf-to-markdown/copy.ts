import type { FileProgressStatus, QueueFilter } from "@/types";
import type { StatusCounts } from "@/state";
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
    "Suas notas ficam em Markdown comum para você ler aqui mesmo no Folio. Se quiser, também pode escolher seu cofre do Obsidian.",
  emptySubfolderLabel: "Subpasta",
  emptySubfolderHint: "As notas vão para <pasta>/<subpasta>/.",
  useDefaultDestination: "Usar Documentos/Folio",
  chooseOtherFolder: "Escolher outra pasta",
  emptyButton: "Escolher pasta",
  configHint: "Fica salvo em ~/.config/folio/config.toml",

  dropIdle: "Arraste PDFs ou pastas para cá",
  dropActive: "Pode soltar!",
  dropSubtitle: "Só PDFs digitais (não escaneados). Pode soltar pastas inteiras — eu processo em paralelo.",
  chooseFiles: "Escolher arquivos",
  chooseFolder: "Escolher pasta",
  expanding: "Procurando PDFs…",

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
  cancelAll: "Cancelar fila",
  cancelRow: "Cancelar",
  retryAllFailed: "Tentar falhas",
  readNote: "Ler",
  openInObsidian: "Abrir no Obsidian",
  retry: "Tentar de novo",
  skippedHint: "A nota já existia",
  cancelledHint: "Cancelado antes de começar",
  warningsLabel: "Avisos",
  emptyFilter: "Nenhum arquivo com esse status na fila.",

  filterAll: "Todos",
  status: {
    queued: "Na fila",
    converting: "Convertendo",
    written: "Pronto",
    skipped: "Já existia",
    error: "Erro",
    cancelled: "Cancelado",
  } satisfies Record<FileProgressStatus, string>,

  filterLabel(filter: QueueFilter): string {
    return filter === "all" ? copy.filterAll : copy.status[filter];
  },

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
  expandError: "Não consegui abrir as pastas que você escolheu.",
  convertError: "Não consegui começar a conversão.",
  cancelError: "Não consegui cancelar a fila.",
  openError: "Não consegui abrir no Obsidian.",
  pickError: "Não consegui abrir a janela de arquivos.",
  destinationSaved(path: string): string {
    return `Combinado! Suas notas vão para ${path}.`;
  },

  liveSummary(total: number, counts: StatusCounts): string {
    if (total === 0) return "";
    const active = counts.queued + counts.converting;
    const done = total - active;
    if (active > 0) {
      return `Fila de conversão: ${done} de ${total} concluídos, ${active} em andamento.`;
    }
    const parts: string[] = [];
    if (counts.written > 0) parts.push(`${counts.written} prontos`);
    if (counts.skipped > 0) parts.push(`${counts.skipped} já existiam`);
    if (counts.error > 0) parts.push(`${counts.error} com erro`);
    if (counts.cancelled > 0) parts.push(`${counts.cancelled} cancelados`);
    return `Fila concluída: ${parts.join(", ")}.`;
  },
} as const;

export type BatchTone = "celebrate" | "success" | "warning" | "info" | "error";

/** What Folio says when a batch settles, and in which tone. */
export function batchMessage(outcome: BatchOutcome): { tone: BatchTone; text: string } {
  const { written, skipped, errors, cancelled } = outcome;
  const total = written + skipped + errors + cancelled;

  if (total === 0) {
    return { tone: "info", text: "Nada para converter." };
  }
  if (errors === 0 && skipped === 0 && cancelled === 0) {
    return {
      tone: "celebrate",
      text: written === 1 ? "Pronto! Seu PDF virou nota ✨" : `Pronto! ${written} PDFs viraram notas ✨`,
    };
  }
  if (cancelled === total) {
    return {
      tone: "info",
      text:
        cancelled === 1
          ? "Cancelado! Tirei esse PDF da fila."
          : `Cancelado! Tirei ${cancelled} PDFs da fila.`,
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
  if (cancelled > 0) parts.push(cancelled === 1 ? "1 cancelado" : `${cancelled} cancelados`);
  const list = parts.length > 1 ? `${parts.slice(0, -1).join(", ")} e ${parts.at(-1)}` : parts[0];

  const tone: BatchTone = errors > 0 ? "warning" : written > 0 ? "success" : "info";
  return {
    tone,
    text: `Terminei! ${list}.${errors > 0 ? " Dá uma olhada na fila." : ""}`,
  };
}
