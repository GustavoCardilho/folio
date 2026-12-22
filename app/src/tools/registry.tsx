import { BookOpen } from "@/components/animate-ui/icons/book-open";
import { FileText } from "@/components/animate-ui/icons/file-text";
import { Layers } from "@/components/animate-ui/icons/layers";
import { Scissors } from "@/components/animate-ui/icons/scissors";

import { MarkdownReaderPage } from "./markdown-reader/MarkdownReaderPage";
import { READER_TOOL_ID } from "./markdown-reader/reader";
import { MergePdfPage } from "./merge-pdf/MergePdfPage";
import { MERGE_TOOL_ID } from "./merge-pdf/merger";
import { PdfToMarkdownPage } from "./pdf-to-markdown/PdfToMarkdownPage";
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
    id: MERGE_TOOL_ID,
    name: "Mesclar PDFs",
    tagline: "Junte vários PDFs em um só",
    category: "organize",
    icon: Layers,
    status: "ready",
    Page: MergePdfPage,
  },
  {
    id: "split-pdf",
    name: "Dividir PDF",
    tagline: "Separe páginas em arquivos novos",
    category: "organize",
    icon: Scissors,
    status: "soon",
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
