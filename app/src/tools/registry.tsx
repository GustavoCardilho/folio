import { BookOpen } from "@/components/animate-ui/icons/book-open";
import { FileText } from "@/components/animate-ui/icons/file-text";
import { Hash } from "@/components/animate-ui/icons/hash";
import { Layers } from "@/components/animate-ui/icons/layers";
import { LayoutGrid } from "@/components/animate-ui/icons/layout-grid";
import { Lock } from "@/components/animate-ui/icons/lock";
import { LockOpen } from "@/components/animate-ui/icons/lock-open";
import { RotateCw } from "@/components/animate-ui/icons/rotate-cw";
import { Scissors } from "@/components/animate-ui/icons/scissors";
import { Stamp } from "@/components/animate-ui/icons/stamp";

import { MarkdownReaderPage } from "./markdown-reader/MarkdownReaderPage";
import { READER_TOOL_ID } from "./markdown-reader/reader";
import { MergePdfPage } from "./merge-pdf/MergePdfPage";
import { MERGE_TOOL_ID } from "./merge-pdf/merger";
import { NumberPagesPdfPage, NUMBER_PAGES_TOOL_ID } from "./number-pages-pdf/NumberPagesPdfPage";
import { OrganizePdfPage, ORGANIZE_TOOL_ID } from "./organize-pdf/OrganizePdfPage";
import { PdfReaderPage } from "./pdf-reader/PdfReaderPage";
import { PDF_READER_TOOL_ID } from "./pdf-reader/reader";
import { PdfToMarkdownPage } from "./pdf-to-markdown/PdfToMarkdownPage";
import { ProtectPdfPage, PROTECT_TOOL_ID } from "./protect-pdf/ProtectPdfPage";
import { RotatePdfPage, ROTATE_TOOL_ID } from "./rotate-pdf/RotatePdfPage";
import { SplitPdfPage, SPLIT_TOOL_ID } from "./split-pdf/SplitPdfPage";
import { UnlockPdfPage, UNLOCK_TOOL_ID } from "./unlock-pdf/UnlockPdfPage";
import { WatermarkPdfPage, WATERMARK_TOOL_ID } from "./watermark-pdf/WatermarkPdfPage";
import type { ToolCategory, ToolDefinition } from "./types";

export const TOOLS: ToolDefinition[] = [
  {
    id: "pdf-to-markdown",
    name: "PDF → Markdown",
    tagline: "Transforme PDFs em notas editáveis",
    category: "convert",
    icon: FileText,
    status: "ready",
    Page: PdfToMarkdownPage,
  },
  {
    id: READER_TOOL_ID,
    name: "Leitor de Markdown",
    tagline: "Leia suas notas aqui mesmo",
    category: "read",
    icon: BookOpen,
    status: "ready",
    Page: MarkdownReaderPage,
  },
  {
    id: PDF_READER_TOOL_ID,
    name: "Leitor de PDF",
    tagline: "Leia, busque e copie texto de PDFs",
    category: "read",
    icon: FileText,
    status: "ready",
    Page: PdfReaderPage,
  },
  {
    id: MERGE_TOOL_ID,
    name: "Mesclar PDFs",
    tagline: "Junte vários PDFs em um só",
    category: "organize",
    icon: Layers,
    status: "ready",
    Page: MergePdfPage,
  },
  {
    id: SPLIT_TOOL_ID,
    name: "Dividir PDF",
    tagline: "Separe páginas em arquivos novos",
    category: "organize",
    icon: Scissors,
    status: "ready",
    Page: SplitPdfPage,
  },
  {
    id: ORGANIZE_TOOL_ID,
    name: "Organizar PDF",
    tagline: "Reordene, duplique, gire ou remova páginas",
    category: "organize",
    icon: LayoutGrid,
    status: "ready",
    Page: OrganizePdfPage,
  },
  {
    id: ROTATE_TOOL_ID,
    name: "Girar PDF",
    tagline: "Gire todas as páginas ou só as selecionadas",
    category: "organize",
    icon: RotateCw,
    status: "ready",
    Page: RotatePdfPage,
  },
  {
    id: WATERMARK_TOOL_ID,
    name: "Marca d'água",
    tagline: "Aplique texto ou imagem com prévia real",
    category: "edit",
    icon: Stamp,
    status: "ready",
    Page: WatermarkPdfPage,
  },
  {
    id: NUMBER_PAGES_TOOL_ID,
    name: "Números de página",
    tagline: "Numere páginas no formato que preferir",
    category: "edit",
    icon: Hash,
    status: "ready",
    Page: NumberPagesPdfPage,
  },
  {
    id: PROTECT_TOOL_ID,
    name: "Proteger PDF",
    tagline: "Adicione senha AES-256 ao seu PDF",
    category: "security",
    icon: Lock,
    status: "ready",
    Page: ProtectPdfPage,
  },
  {
    id: UNLOCK_TOOL_ID,
    name: "Desbloquear PDF",
    tagline: "Salve uma cópia sem senha",
    category: "security",
    icon: LockOpen,
    status: "ready",
    Page: UnlockPdfPage,
  },
];

export const CATEGORY_LABELS: Record<ToolCategory, string> = {
  convert: "Converter",
  read: "Ler",
  organize: "Organizar",
  edit: "Editar",
  security: "Segurança",
  optimize: "Otimizar",
};

export function findTool(id: string): ToolDefinition | undefined {
  return TOOLS.find((tool) => tool.id === id);
}

/** Categories in declared order with their tools; empty categories are omitted. */
export function toolsByCategory(
  tools: readonly ToolDefinition[] = TOOLS,
): { category: ToolCategory; label: string; tools: ToolDefinition[] }[] {
  return (Object.keys(CATEGORY_LABELS) as ToolCategory[])
    .map((category) => ({
      category,
      label: CATEGORY_LABELS[category],
      tools: tools.filter((tool) => tool.category === category),
    }))
    .filter((group) => group.tools.length > 0);
}
