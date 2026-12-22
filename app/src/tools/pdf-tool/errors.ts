import type { FolioTone } from "@/folio/folio";
import { formatCount } from "@/tools/merge-pdf/copy";
import { splitPath } from "@/tools/merge-pdf/list";
import type { PdfToolError, PdfToolErrorCode } from "./types";

const ERROR_CODES: ReadonlySet<string> = new Set<PdfToolErrorCode>([
  "missing",
  "encrypted",
  "wrong_password",
  "restricted",
  "not_encrypted",
  "already_protected",
  "weak_password",
  "range_empty",
  "range_invalid_part",
  "range_out_of_bounds",
  "range_reversed",
  "too_many_parts",
  "unreadable",
  "output_is_input",
  "output_exists",
  "write_failed",
  "page_out_of_range",
  "unsupported_text",
  "invalid_image",
  "invalid_options",
  "cancelled",
  "busy",
  "not_found",
  "internal",
]);

export const MIN_PASSWORD_CHARS = 4;
export const MAX_PASSWORD_BYTES = 127;

/** Case-insensitive check for `.pdf` paths. */
export function isPdfPath(path: string): boolean {
  return /\.pdf$/i.test(path.trim());
}

/** Suggest `<stem> (<suffix>).pdf` in the input file's folder (POSIX + Windows safe). */
export function suggestToolOutputPath(inputPath: string, suffix: string): string {
  const { dir, fileName, sep } = splitPath(inputPath);
  const stem = fileName.replace(/\.pdf$/i, "") || "documento";
  const outputName = `${stem} (${suffix}).pdf`;
  if (!dir) return outputName;
  if (dir.endsWith("/") || dir.endsWith("\\")) return `${dir}${outputName}`;
  return `${dir}${sep}${outputName}`;
}

/** Return the file stem without `.pdf`. */
export function pdfStem(inputPath: string): string {
  const { fileName } = splitPath(inputPath);
  return fileName.replace(/\.pdf$/i, "") || "documento";
}

/** Validate a new password locally before invoking Rust. Never includes the password in the error. */
export function validateNewPassword(
  password: string,
  confirmation: string,
): { ok: true } | { ok: false; field: "password" | "confirm"; message: string } {
  if (password.includes("\0")) {
    return {
      ok: false,
      field: "password",
      message: "Essa senha contém um caractere inválido.",
    };
  }
  const chars = Array.from(password).length;
  if (chars < MIN_PASSWORD_CHARS) {
    return {
      ok: false,
      field: "password",
      message: `Use pelo menos ${MIN_PASSWORD_CHARS} caracteres.`,
    };
  }
  const utf8Bytes = new TextEncoder().encode(password).length;
  if (utf8Bytes > MAX_PASSWORD_BYTES) {
    return {
      ok: false,
      field: "password",
      message: `A senha é longa demais (máximo de ${MAX_PASSWORD_BYTES} bytes).`,
    };
  }
  if (password !== confirmation) {
    return {
      ok: false,
      field: "confirm",
      message: "As duas senhas não conferem.",
    };
  }
  return { ok: true };
}

function unknownDetail(err: unknown): string {
  if (typeof err === "string") return err;
  if (err instanceof Error) return err.message;
  try {
    return JSON.stringify(err);
  } catch {
    return String(err);
  }
}

function optString(val: unknown): string | null {
  return typeof val === "string" ? val : null;
}

function optNumber(val: unknown): number | null {
  return typeof val === "number" && Number.isFinite(val) ? val : null;
}

/** Normalize an IPC rejection into a typed `PdfToolError`. */
export function parsePdfToolError(err: unknown): PdfToolError {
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
    if (typeof obj.code === "string" && ERROR_CODES.has(obj.code)) {
      return {
        code: obj.code as PdfToolErrorCode,
        path: optString(obj.path),
        detail: optString(obj.detail),
        part: optString(obj.part),
        page: optNumber(obj.page),
        pages: optNumber(obj.pages),
        start: optNumber(obj.start),
        end: optNumber(obj.end),
        count: optNumber(obj.count),
        max: optNumber(obj.max),
      };
    }
  }

  return {
    code: "internal",
    path: null,
    detail: unknownDetail(err),
    part: null,
    page: null,
    pages: null,
    start: null,
    end: null,
    count: null,
    max: null,
  };
}

/** Plain Portuguese inline message for split range and limit errors. */
export function formatRangeError(error: PdfToolError): string {
  switch (error.code) {
    case "range_empty":
      return "Digite pelo menos uma página ou intervalo (ex.: 1-3, 5, 8-).";
    case "range_invalid_part":
      if (!error.part) {
        return "Há uma vírgula sobrando nos intervalos. Remova partes vazias.";
      }
      return `Não entendi “${error.part}”. Use números ou intervalos como 1-3, 5, 8-.`;
    case "range_out_of_bounds": {
      const total = error.pages ?? 0;
      const totalLabel = total === 1 ? "1 página" : `${formatCount(total)} páginas`;
      if (error.page === 0) {
        return error.part
          ? `A numeração começa em 1 — “${error.part}” não é válido.`
          : "A numeração de páginas começa em 1.";
      }
      if (error.part && error.page !== null) {
        return `A página ${formatCount(error.page)} em “${error.part}” não existe (o PDF tem ${totalLabel}).`;
      }
      return `Esse intervalo passa do limite do PDF (${totalLabel}).`;
    }
    case "range_reversed":
      if (error.part && error.start !== null && error.end !== null) {
        return `Em “${error.part}”, a página inicial (${formatCount(error.start)}) é maior que a final (${formatCount(error.end)}).`;
      }
      return "O número inicial do intervalo não pode ser maior que o final.";
    case "too_many_parts": {
      const max = error.max ?? 2000;
      if (error.count !== null) {
        return `Isso criaria ${formatCount(error.count)} arquivos, mas o limite é ${formatCount(max)}.`;
      }
      return `Essa divisão passa do limite de ${formatCount(max)} arquivos.`;
    }
    default:
      return formatPdfToolError(error).text;
  }
}

export interface PdfToolErrorMessage {
  tone: FolioTone;
  text: string;
  detail?: string;
}

/** Map any `PdfToolError` to a message in Folio's voice. */
export function formatPdfToolError(error: PdfToolError): PdfToolErrorMessage {
  const name = error.path ? splitPath(error.path).fileName || error.path : null;
  const detail = error.detail ?? undefined;

  switch (error.code) {
    case "cancelled":
      return { tone: "info", text: "Parei por aqui. Nenhum arquivo foi alterado." };
    case "missing":
      return {
        tone: "error",
        text: name
          ? `Não encontrei “${name}”. Veja se ele foi movido ou apagado.`
          : "Não encontrei esse arquivo. Veja se ele foi movido ou apagado.",
        detail,
      };
    case "encrypted":
      return {
        tone: "info",
        text: name ? `“${name}” pede senha para abrir.` : "Esse PDF pede senha para abrir.",
      };
    case "wrong_password":
      return {
        tone: "error",
        text: "Senha incorreta. Tente de novo.",
      };
    case "restricted":
      return {
        tone: "info",
        text: "Esse PDF abre sem senha, mas tem permissões bloqueadas. Informe a senha de permissões para desbloquear.",
      };
    case "not_encrypted":
      return {
        tone: "info",
        text: "Esse PDF já está desbloqueado — não tem senha nem restrições.",
      };
    case "already_protected":
      return {
        tone: "info",
        text: "Esse PDF já tem senha. Informe a senha atual para definir uma nova.",
      };
    case "weak_password":
      return {
        tone: "error",
        text: `Escolha uma senha com pelo menos ${MIN_PASSWORD_CHARS} caracteres.`,
        detail,
      };
    case "range_empty":
    case "range_invalid_part":
    case "range_out_of_bounds":
    case "range_reversed":
    case "too_many_parts":
      return { tone: "error", text: formatRangeError(error) };
    case "unreadable":
      return {
        tone: "error",
        text: name
          ? `Não consegui ler “${name}”. Ele pode estar corrompido ou não ser um PDF válido.`
          : "Não consegui ler esse PDF. Ele pode estar corrompido.",
        detail,
      };
    case "output_is_input":
      return {
        tone: "error",
        text: "Não posso salvar por cima do arquivo original. Escolha outro nome ou pasta.",
      };
    case "output_exists":
      return {
        tone: "error",
        text: name
          ? `Já existe um arquivo chamado “${name}” nessa pasta. Ative a substituição ou escolha outra pasta.`
          : "Já existe um arquivo com esse nome nessa pasta. Escolha outro destino ou permita substituir.",
      };
    case "write_failed":
      return {
        tone: "error",
        text: "Não consegui salvar o arquivo. Veja se a pasta tem espaço e permissão de escrita.",
        detail,
      };
    case "page_out_of_range":
      return {
        tone: "error",
        text: "Essa página não existe nesse PDF.",
      };
    case "unsupported_text":
      return {
        tone: "error",
        text: detail
          ? `Esses caracteres não cabem na fonte do carimbo: ${detail}.`
          : "Alguns caracteres desse texto não são suportados pela fonte do carimbo.",
      };
    case "invalid_image":
      return {
        tone: "error",
        text: "Não consegui usar essa imagem. Escolha um arquivo PNG ou JPEG válido.",
        detail,
      };
    case "invalid_options":
      return {
        tone: "error",
        text: "Alguma opção escolhida não é válida. Revise os campos e tente de novo.",
        detail,
      };
    case "busy":
      return {
        tone: "error",
        text: "Já estou processando outro PDF agora. Espera eu terminar e tenta de novo.",
      };
    case "not_found":
      return {
        tone: "error",
        text: "Esse PDF foi fechado. Abra o arquivo de novo para continuar.",
      };
    case "internal":
      return {
        tone: "error",
        text: "Algo deu errado por aqui. Quer tentar de novo?",
        detail,
      };
  }
}

/** Warning message when a tool strips a digital signature from an input PDF. */
export function signedInputWarning(path: string): string {
  const name = splitPath(path).fileName || path;
  return `“${name}” tinha assinatura digital — no novo PDF ela deixa de valer.`;
}
