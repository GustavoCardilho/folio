import type { FileProgressStatus, QueueFilter, SkipReason } from "@/types";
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
  readNoteAction: "Ler nota",
  readFirstNoteAction: "Ler primeira nota",
  revealFolder: "Mostrar na pasta",
  revealError: "Não consegui abrir a pasta do arquivo.",
  openInObsidian: "Abrir no Obsidian",
  retry: "Tentar de novo",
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

  statusLabel(status: FileProgressStatus, skipReason?: SkipReason | null): string {
    if (status === "skipped") {
      if (skipReason === "duplicate_in_batch") return "Repetido";
      if (skipReason === "ambiguous_note") return "Várias notas";
    }
    return copy.status[status];
  },

  skippedHint(reason?: SkipReason | null): string {
    if (reason === "duplicate_in_batch") return "PDF repetido neste lote";
    if (reason === "ambiguous_note") return "Mais de uma nota corresponde a este PDF";
    return "A nota já existia";
  },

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
    if (counts.skipped > 0) parts.push(`${counts.skipped} pulados`);
    if (counts.error > 0) parts.push(`${counts.error} com erro`);
    if (counts.cancelled > 0) parts.push(`${counts.cancelled} cancelados`);
    return `Fila concluída: ${parts.join(", ")}.`;
  },
} as const;

/**
 * Translate known backend English warnings into Brazilian Portuguese in Folio's
 * voice. Returns `null` for CLI-only skip hints already represented by `skipReason`.
 */
export function formatWarning(warning: string, skipReason?: SkipReason | null): string | null {
  const trimmed = warning.trim();
  if (!trimmed) return null;

  if (
    skipReason === "already_exists" &&
    /^note already exists/i.test(trimmed)
  ) {
    return null;
  }
  if (
    skipReason === "duplicate_in_batch" &&
    /^duplicate PDF in this batch/i.test(trimmed)
  ) {
    return null;
  }

  const ambiguous = trimmed.match(
    /^multiple notes match this PDF(?:; left all untouched)?:\s*(.+)$/i,
  );
  if (ambiguous) {
    return `Encontrei mais de uma nota para este PDF e deixei todas intactas: ${ambiguous[1]}.`;
  }

  if (/^image engine not found\b/i.test(trimmed)) {
    return "Não encontrei o extrator de imagens; salvei só o texto.";
  }

  const spawnFail = trimmed.match(
    /^could not start image engine(?: via uv)?:\s*(.+?)(?:\s*\(images skipped\))?$/i,
  );
  if (spawnFail) {
    return `Não consegui iniciar o extrator de imagens; salvei só o texto (${spawnFail[1]}).`;
  }

  const engineFail = trimmed.match(
    /^image engine failed:\s*(.+?)(?:\s*\(images skipped\))?$/i,
  );
  if (engineFail) {
    return `O extrator de imagens falhou; salvei só o texto (${engineFail[1]}).`;
  }

  const imagesSkipped = trimmed.match(/^(.+?)\s*\(images skipped\)$/i);
  if (imagesSkipped) {
    return `Não consegui extrair as imagens; salvei só o texto (${imagesSkipped[1]}).`;
  }

  const crossref = trimmed.match(/^crossref:\s*(.+)$/i);
  if (crossref) {
    return `Não consegui consultar os metadados no CrossRef (${crossref[1]}).`;
  }

  const pageSkipped = trimmed.match(/^page (\d+): skipped due to error:\s*(.+)$/i);
  if (pageSkipped) {
    return `Página ${pageSkipped[1]}: não consegui analisar as figuras (${pageSkipped[2]}).`;
  }

  const writeFig = trimmed.match(/^page (\d+): failed to write figure at .+?:\s*(.+)$/i);
  if (writeFig) {
    return `Página ${writeFig[1]}: não consegui salvar uma figura (${writeFig[2]}).`;
  }

  const locateImg = trimmed.match(/^page (\d+): failed to locate image xref .+?:\s*(.+)$/i);
  if (locateImg) {
    return `Página ${locateImg[1]}: não consegui localizar uma imagem (${locateImg[2]}).`;
  }

  const vectorDraw = trimmed.match(/^page (\d+): failed to read vector drawings:\s*(.+)$/i);
  if (vectorDraw) {
    return `Página ${vectorDraw[1]}: não consegui ler desenhos vetoriais (${vectorDraw[2]}).`;
  }

  const mupdf = trimmed.match(/^mupdf:\s*(.+)$/i);
  if (mupdf) {
    return `Aviso ao ler o PDF: ${mupdf[1]}`;
  }

  return trimmed;
}

export function formatWarnings(
  warnings: readonly string[],
  skipReason?: SkipReason | null,
): string[] {
  const out: string[] = [];
  for (let i = 0; i < warnings.length; i += 1) {
    const formatted = formatWarning(warnings[i], skipReason);
    if (formatted !== null) out.push(formatted);
  }
  return out;
}

/** Localize known structured backend errors shown in queue rows. */
export function formatErrorMessage(error: string): string {
  const trimmed = error.trim();
  const overwriteFigures = trimmed.match(
    /^refusing to overwrite note with existing figures because image extraction failed:\s*(.+)$/i,
  );
  if (overwriteFigures) {
    return `Não sobrescrevi esta nota porque ela já tem figuras e o extrator de imagens falhou (${overwriteFigures[1]}).`;
  }
  return trimmed;
}

export type BatchTone = "celebrate" | "success" | "warning" | "info" | "error";

function resolveSkipBreakdown(outcome: BatchOutcome): {
  alreadyExists: number;
  duplicate: number;
  ambiguous: number;
} {
  if (!outcome.skipReasons) {
    return { alreadyExists: outcome.skipped, duplicate: 0, ambiguous: 0 };
  }
  const alreadyExists = outcome.skipReasons.already_exists ?? 0;
  const duplicate = outcome.skipReasons.duplicate_in_batch ?? 0;
  const ambiguous = outcome.skipReasons.ambiguous_note ?? 0;
  const accounted = alreadyExists + duplicate + ambiguous;
  return {
    alreadyExists: alreadyExists + Math.max(0, outcome.skipped - accounted),
    duplicate,
    ambiguous,
  };
}

function joinPortugueseList(parts: readonly string[]): string {
  return parts.length > 1 ? `${parts.slice(0, -1).join(", ")} e ${parts.at(-1)}` : parts[0];
}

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

  const { alreadyExists, duplicate, ambiguous } = resolveSkipBreakdown(outcome);

  if (skipped === total) {
    if (alreadyExists === skipped) {
      return {
        tone: "info",
        text:
          skipped === 1
            ? "Essa nota já existia, então deixei como estava. Ligue “Sobrescrever existentes” para refazer."
            : `Essas ${skipped} notas já existiam, então deixei como estavam. Ligue “Sobrescrever existentes” para refazer.`,
      };
    }
    if (duplicate === skipped) {
      return {
        tone: "info",
        text:
          skipped === 1
            ? "Esse PDF era cópia repetida neste lote, então pulei."
            : `Esses ${skipped} PDFs eram cópias repetidas neste lote, então pulei.`,
      };
    }
    if (ambiguous === skipped) {
      return {
        tone: "warning",
        text:
          skipped === 1
            ? "Encontrei mais de uma nota para esse PDF e não mexi em nenhuma. Veja os nomes na fila."
            : `Encontrei mais de uma nota para esses ${skipped} PDFs e não mexi em nenhuma. Veja os nomes na fila.`,
      };
    }

    const skipParts: string[] = [];
    if (alreadyExists > 0) {
      skipParts.push(alreadyExists === 1 ? "1 já existia" : `${alreadyExists} já existiam`);
    }
    if (duplicate > 0) {
      skipParts.push(duplicate === 1 ? "1 era cópia repetida" : `${duplicate} eram cópias repetidas`);
    }
    if (ambiguous > 0) {
      skipParts.push(ambiguous === 1 ? "1 tinha mais de uma nota" : `${ambiguous} tinham mais de uma nota`);
    }
    const hint = alreadyExists > 0
      ? " Ligue “Sobrescrever existentes” para refazer as que já existiam."
      : ambiguous > 0
        ? " Veja os nomes na fila."
        : "";
    return {
      tone: ambiguous > 0 ? "warning" : "info",
      text: `Não escrevi nada novo: ${joinPortugueseList(skipParts)}.${hint}`,
    };
  }

  const parts: string[] = [];
  if (written > 0) parts.push(written === 1 ? "1 virou nota" : `${written} viraram notas`);
  if (alreadyExists > 0) {
    parts.push(alreadyExists === 1 ? "1 já existia" : `${alreadyExists} já existiam`);
  }
  if (duplicate > 0) {
    parts.push(duplicate === 1 ? "1 era cópia repetida" : `${duplicate} eram cópias repetidas`);
  }
  if (ambiguous > 0) {
    parts.push(ambiguous === 1 ? "1 tinha mais de uma nota" : `${ambiguous} tinham mais de uma nota`);
  }
  if (errors > 0) parts.push(errors === 1 ? "1 deu erro" : `${errors} deram erro`);
  if (cancelled > 0) parts.push(cancelled === 1 ? "1 cancelado" : `${cancelled} cancelados`);
  const list = joinPortugueseList(parts);

  const needsAttention = errors > 0 || ambiguous > 0;
  const tone: BatchTone = needsAttention ? "warning" : written > 0 ? "success" : "info";
  return {
    tone,
    text: `Terminei! ${list}.${needsAttention ? " Dá uma olhada na fila." : ""}`,
  };
}
