import type { FolioTone } from "@/folio/folio";
import { splitPath } from "./list";
import type { MergeError, MergeErrorCode, MergeProgress, MergeReport, PdfProblem } from "./types";

const MERGE_ERROR_CODES: ReadonlySet<string> = new Set<MergeErrorCode>([
  "no_inputs",
  "missing",
  "encrypted",
  "unreadable",
  "output_is_input",
  "write_failed",
  "cancelled",
  "busy",
  "internal",
]);

/** Format byte sizes for Brazilian Portuguese readers (e.g. "3,4 MB"). */
export function formatBytes(bytes: number): string {
  if (!Number.isFinite(bytes) || bytes <= 0) return "0 B";
  const units = ["B", "KB", "MB", "GB", "TB"];
  let value = bytes;
  let unit = 0;
  while (value >= 1024 && unit < units.length - 1) {
    value /= 1024;
    unit += 1;
  }
  const decimals = unit === 0 ? 0 : value >= 100 ? 0 : 1;
  return `${value.toLocaleString("pt-BR", { maximumFractionDigits: decimals })} ${units[unit]}`;
}

export function formatCount(value: number): string {
  return value.toLocaleString("pt-BR");
}

/** Everything the merge tool says, in Folio's voice (Brazilian Portuguese). */
export const copy = {
  title: "Mesclar PDFs",
  description: "Junte vários PDFs em um só, na ordem que você quiser, sem mexer nos originais.",

  dropIdle: "Arraste PDFs ou pastas para cá",
  dropActive: "Pode soltar!",
  dropSubtitle: "Os arquivos entram em ordem natural. Depois você arruma a ordem como quiser.",
  dropCompactIdle: "Arraste mais PDFs ou pastas para adicionar ao final",
  dropCompactActive: "Pode soltar para adicionar ao final!",
  dropLocked: "Estou juntando seus PDFs. Já libero a lista.",
  chooseFiles: "Escolher arquivos",
  chooseFolder: "Escolher pasta",
  addFiles: "Arquivos",
  addFolder: "Pasta",
  expanding: "Procurando PDFs…",

  listTitle: "Ordem dos arquivos",
  sortByName: "Ordenar por nome",
  reverseOrder: "Inverter",
  clearList: "Limpar",
  removeProblems: "Remover os que têm problema",
  mergeButton: "Mesclar",
  cancelButton: "Cancelar",
  cancellingButton: "Cancelando…",
  openPdf: "Abrir",
  viewPdf: "Ver PDF",
  revealFile: "Mostrar na pasta",
  protectPdf: "Proteger com senha",
  mergeOthers: "Mesclar outros",

  inspectingRow: "Lendo…",
  readyHint: "Os originais continuam intactos; vou pedir onde salvar o novo PDF.",

  problemLabel: {
    encrypted: "Pede senha",
    unreadable: "Não deu para ler",
    missing: "Não encontrado",
  } satisfies Record<PdfProblem, string>,

  fileCount(count: number): string {
    return count === 1 ? "1 arquivo" : `${formatCount(count)} arquivos`;
  },
  pageCount(count: number): string {
    return count === 1 ? "1 página" : `${formatCount(count)} páginas`;
  },
  inspectingCount(count: number): string {
    return count === 1 ? "lendo 1 arquivo…" : `lendo ${formatCount(count)} arquivos…`;
  },
  problemCount(count: number): string {
    return count === 1 ? "1 arquivo com problema" : `${formatCount(count)} arquivos com problema`;
  },

  blockHint(
    reason: "need_two" | "expanding" | "inspecting" | "problems",
    stats: { problems: number; inspecting: number },
    isExpanding = false,
  ): string {
    if (reason === "problems") {
      const base =
        stats.problems === 1
          ? "1 arquivo tem problema — remova para poder mesclar."
          : `${formatCount(stats.problems)} arquivos têm problema — remova para poder mesclar.`;
      if (isExpanding) return `${base} Ainda procurando mais PDFs.`;
      return stats.inspecting > 0 ? `${base} Ainda lendo mais ${formatCount(stats.inspecting)}.` : base;
    }
    if (reason === "expanding") {
      return "Procurando PDFs nas pastas… assim que terminar você já pode mesclar.";
    }
    if (reason === "inspecting") {
      return stats.inspecting === 1
        ? "Lendo 1 arquivo… assim que terminar você já pode mesclar."
        : `Lendo ${formatCount(stats.inspecting)} arquivos… assim que terminar você já pode mesclar.`;
    }
    return "Adicione pelo menos mais 1 PDF para poder mesclar.";
  },

  progressLabel(progress: MergeProgress | null, totalFiles: number): string {
    if (!progress) {
      return `Preparando ${copy.fileCount(totalFiles)}…`;
    }
    if (progress.phase === "saving") {
      return "Salvando o PDF final…";
    }
    const total = progress.total > 0 ? progress.total : totalFiles;
    const done = Math.min(progress.done, total);
    return `Lendo os arquivos… ${formatCount(done)} de ${formatCount(total)}`;
  },

  ignoredNonPdf(count: number): string {
    return count === 1
      ? "Deixei 1 arquivo de fora: só dá para juntar PDFs."
      : `Deixei ${formatCount(count)} arquivos de fora: só dá para juntar PDFs.`;
  },
  noPdf: "Não achei nenhum PDF aí. Tente arrastar arquivos .pdf ou uma pasta com eles.",
  queuedWhileMerging(count: number): string {
    return count === 1
      ? "Guardei 1 PDF aqui — coloco na lista assim que eu terminar de juntar."
      : `Guardei ${formatCount(count)} PDFs aqui — coloco na lista assim que eu terminar de juntar.`;
  },
  expandError: "Não consegui abrir as pastas que você escolheu.",
  inspectError: "Não consegui ler as informações de alguns arquivos.",
  pickError: "Não consegui abrir a janela de arquivos.",
  saveDialogError: "Não consegui abrir a janela para escolher onde salvar.",
  cancelError: "Não consegui cancelar a mesclagem.",
  openPdfError: "Não consegui abrir o PDF gerado.",
  revealFileError: "Não consegui abrir a pasta do arquivo.",

  mergeSuccessTitle(files: number): string {
    return files === 1
      ? "Pronto! 1 PDF salvo"
      : `Pronto! ${formatCount(files)} PDFs viraram um só`;
  },

  mergeSuccess(report: MergeReport): string {
    const name = splitPath(report.output).fileName || report.output;
    return `Pronto! Juntei ${copy.fileCount(report.files)} em “${name}” (${copy.pageCount(report.pages)}, ${formatBytes(report.bytes)}) ✨`;
  },

  signedWarning(signedInputs: readonly string[]): { text: string; detail?: string } {
    const names = signedInputs.map((path) => splitPath(path).fileName || path);
    if (names.length === 1) {
      return {
        text: `“${names[0]}” tinha assinatura digital — no PDF mesclado ela deixa de valer.`,
      };
    }
    return {
      text: `${formatCount(names.length)} arquivos tinham assinatura digital — no PDF mesclado elas deixam de valer.`,
      detail: names.join(", "),
    };
  },

  aria: {
    dragHandle: (name: string) =>
      `Reordenar ${name}. Arraste ou use Espaço e as setas para mover.`,
    moveUp: (name: string) => `Mover ${name} para cima`,
    moveDown: (name: string) => `Mover ${name} para baixo`,
    remove: (name: string) => `Remover ${name} da lista`,
    grabbed: (name: string, position: number, total: number) =>
      `${name} selecionado na posição ${position} de ${total}. Use as setas para mover e Espaço ou Enter para soltar.`,
    moved: (name: string, position: number, total: number) =>
      `${name} movido para a posição ${position} de ${total}.`,
    dropped: (name: string, position: number, total: number) =>
      `${name} solto na posição ${position} de ${total}.`,
    cancelledReorder: (name: string, position: number) =>
      `Reordenação cancelada. ${name} voltou para a posição ${position}.`,
    sortedByName: "Lista ordenada por nome.",
    reversedOrder: "Ordem da lista invertida.",
    removedRow: (name: string) => `${name} removido da lista.`,
    removedProblems: (count: number) =>
      count === 1
        ? "1 arquivo com problema removido."
        : `${formatCount(count)} arquivos com problema removidos.`,
  },
} as const;

function formatUnknownError(err: unknown): string {
  if (typeof err === "string") return err;
  if (err instanceof Error) return err.message;
  try {
    return JSON.stringify(err);
  } catch {
    return String(err);
  }
}

/** Normalize an IPC rejection into a typed `MergeError`. */
export function parseMergeError(err: unknown): MergeError {
  let candidate: unknown = err;
  if (typeof candidate === "string") {
    try {
      const parsed = JSON.parse(candidate) as unknown;
      if (parsed && typeof parsed === "object") candidate = parsed;
    } catch {
      // Plain string error; fall through to internal.
    }
  }

  if (candidate && typeof candidate === "object") {
    const obj = candidate as Record<string, unknown>;
    if (typeof obj.code === "string" && MERGE_ERROR_CODES.has(obj.code)) {
      return {
        code: obj.code as MergeErrorCode,
        path: typeof obj.path === "string" ? obj.path : null,
        detail: typeof obj.detail === "string" ? obj.detail : null,
      };
    }
  }

  return {
    code: "internal",
    path: null,
    detail: formatUnknownError(err),
  };
}

export interface MergeErrorMessage {
  tone: FolioTone;
  text: string;
  detail?: string;
}

/** Map every `MergeError` code to a message in Folio's voice. "cancelled" is not an error. */
export function formatMergeError(error: MergeError): MergeErrorMessage {
  const name = error.path ? splitPath(error.path).fileName || error.path : null;
  const detail = error.detail ?? undefined;

  switch (error.code) {
    case "cancelled":
      return {
        tone: "info",
        text: "Parei por aqui. Sua lista continua como estava.",
      };
    case "no_inputs":
      return {
        tone: "error",
        text: "Preciso de pelo menos dois PDFs na lista para mesclar.",
        detail,
      };
    case "missing":
      return {
        tone: "error",
        text: name
          ? `Não encontrei “${name}”. Veja se ele foi movido ou removido da pasta.`
          : "Não encontrei um dos arquivos. Veja se algum foi movido ou removido.",
        detail,
      };
    case "encrypted":
      return {
        tone: "error",
        text: name
          ? `“${name}” pede senha e ainda não consigo abrir PDFs protegidos. Remova-o da lista para continuar.`
          : "Um dos PDFs pede senha e ainda não consigo abri-lo. Remova-o da lista para continuar.",
        detail,
      };
    case "unreadable":
      return {
        tone: "error",
        text: name
          ? `Não consegui ler “${name}”. Ele pode estar corrompido — remova-o da lista para continuar.`
          : "Não consegui ler um dos PDFs. Ele pode estar corrompido.",
        detail,
      };
    case "output_is_input":
      return {
        tone: "error",
        text: "Não posso salvar por cima de um dos arquivos da lista. Escolha outro nome ou pasta.",
        detail,
      };
    case "write_failed":
      return {
        tone: "error",
        text: "Não consegui salvar o arquivo final. Veja se a pasta tem espaço e permissão de escrita.",
        detail,
      };
    case "busy":
      return {
        tone: "error",
        text: "Já estou mesclando outro arquivo agora. Espera eu terminar e tenta de novo.",
        detail,
      };
    case "internal":
      return {
        tone: "error",
        text: "Algo deu errado por aqui ao juntar os PDFs. Quer tentar de novo?",
        detail,
      };
  }
}
