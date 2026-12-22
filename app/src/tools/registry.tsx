import { BookOpen } from "@/components/animate-ui/icons/book-open";
import { FileText } from "@/components/animate-ui/icons/file-text";
import { Layers } from "@/components/animate-ui/icons/layers";
import { Scissors } from "@/components/animate-ui/icons/scissors";

import { MarkdownReaderPage } from "./markdown-reader/MarkdownReaderPage";
import { READER_TOOL_ID } from "./markdown-reader/reader";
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
    id: "merge-pdf",
    name: "Mesclar PDFs",
    tagline: "Junte vários PDFs em um só",
    category: "organize",
    icon: Layers,
    status: "soon",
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
  optimize: "Otimizar",
};

export function findTool(id: string): ToolDefinition | undefined {
  return TOOLS.find((tool) => tool.id === id);
}
