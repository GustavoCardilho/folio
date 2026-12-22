import type { SuccessCardFact, SuccessCardTone } from "@/components/SuccessCard";
import type { BatchOutcome } from "./batch";
import { formatErrorMessage } from "./copy";

export interface BatchSummaryModel {
  tone: SuccessCardTone;
  title: string;
  description?: string;
  facts: SuccessCardFact[];
  /** Primary CTA kind for the converter's SuccessCard. */
  primaryKind: "read" | "retry" | "none";
  /** Whether to offer "Tentar de novo". */
  canRetry: boolean;
  /** First note path available to open/reveal, if any. */
  firstNote: string | null;
}

function noteWord(count: number): string {
  return count === 1 ? "1 nota" : `${count.toLocaleString("pt-BR")} notas`;
}

function pdfWord(count: number): string {
  return count === 1 ? "1 PDF" : `${count.toLocaleString("pt-BR")} PDFs`;
}

/**
 * Pure presentation rules for the converter's end-of-batch `SuccessCard`.
 * Never returns green (`tone: "success"`) when nothing worked or when errors occurred.
 */
export function buildBatchSummary(
  outcome: BatchOutcome,
  destinationFolder: string | null,
): BatchSummaryModel | null {
  const { written, skipped, errors, cancelled, notes, firstError } = outcome;
  const total = written + skipped + errors + cancelled;
  if (total === 0 || cancelled === total) return null;

  const firstNote = notes[0] ?? null;
  const ambiguous = outcome.skipReasons?.ambiguous_note ?? 0;

  const facts: SuccessCardFact[] = [];
  if (written > 0) facts.push({ value: noteWord(written) });
  if (skipped > 0) {
    facts.push({
      value: skipped === 1 ? "1 já existia" : `${skipped.toLocaleString("pt-BR")} pulados`,
    });
  }
  if (errors > 0) {
    facts.push({
      value: errors === 1 ? "1 com erro" : `${errors.toLocaleString("pt-BR")} com erro`,
    });
  }
  if (cancelled > 0) {
    facts.push({
      value: cancelled === 1 ? "1 cancelado" : `${cancelled.toLocaleString("pt-BR")} cancelados`,
    });
  }
  if (destinationFolder) {
    facts.push({ label: "Pasta", value: destinationFolder, title: destinationFolder });
  }

  // Nothing worked: all failed -> never green.
  if (errors === total) {
    return {
      tone: "error",
      title:
        errors === 1
          ? "Não consegui converter esse PDF"
          : `Não consegui converter nenhum dos ${errors.toLocaleString("pt-BR")} PDFs`,
      description: firstError ? formatErrorMessage(firstError) : "Veja os detalhes na fila abaixo.",
      facts,
      primaryKind: "retry",
      canRetry: true,
      firstNote: null,
    };
  }

  // Any failure (or ambiguous skip) -> warning/partial, never green.
  if (errors > 0) {
    return {
      tone: "partial",
      title:
        errors === 1
          ? "Terminei, mas 1 PDF deu erro"
          : `Terminei, mas ${errors.toLocaleString("pt-BR")} PDFs deram erro`,
      description: firstError
        ? formatErrorMessage(firstError)
        : "Os outros ficaram prontos — dá para tentar só os que falharam.",
      facts,
      primaryKind: "retry",
      canRetry: true,
      firstNote,
    };
  }

  // Nothing new written (all skipped): never green.
  if (written === 0) {
    const title =
      ambiguous > 0
        ? ambiguous === 1
          ? "Encontrei mais de uma nota para esse PDF"
          : `Encontrei mais de uma nota para ${pdfWord(ambiguous)}`
        : skipped === 1
          ? "Essa nota já existia"
          : `Essas ${skipped.toLocaleString("pt-BR")} notas já existiam`;
    const description =
      ambiguous > 0
        ? "Deixei as notas intactas para não sobrescrever nada."
        : "Deixei como estava. Ligue “Sobrescrever existentes” se quiser refazer.";
    return {
      tone: "partial",
      title,
      description,
      facts,
      primaryKind: firstNote ? "read" : "none",
      canRetry: false,
      firstNote,
    };
  }

  // Written > 0 and no errors: green success (unless ambiguous skips need attention).
  if (ambiguous > 0) {
    return {
      tone: "partial",
      title:
        written === 1
          ? "1 PDF virou nota, mas há arquivos ambíguos"
          : `${pdfWord(written)} viraram notas, mas há arquivos ambíguos`,
      description: "Deixei os arquivos com mais de uma nota intactos. Veja os avisos na fila.",
      facts,
      primaryKind: firstNote ? "read" : "none",
      canRetry: false,
      firstNote,
    };
  }

  return {
    tone: "success",
    title:
      written === 1
        ? "Pronto! 1 PDF virou nota"
        : `Pronto! ${pdfWord(written)} viraram notas`,
    description:
      skipped > 0
        ? "As notas novas já estão prontas para ler ao lado."
        : "Suas notas já estão prontas para ler aqui mesmo.",
    facts,
    primaryKind: firstNote ? "read" : "none",
    canRetry: false,
    firstNote,
  };
}
