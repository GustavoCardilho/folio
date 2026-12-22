import type { NoteError } from "./types";

/** Everything the reader says, in Folio's voice (Brazilian Portuguese). */
export const copy = {
  title: "Leitor de Markdown",
  description: "Suas notas, prontas para ler. Abra qualquer arquivo .md do computador.",

  openFile: "Abrir arquivo",
  filterLabel: "Filtrar notas",
  filterPlaceholder: "Filtrar por título, autor ou ano",
  listLabel: "Notas",
  loading: "Carregando notas…",
  count(shown: number, total: number): string {
    const notes = (n: number) => (n === 1 ? "1 nota" : `${n.toLocaleString("pt-BR")} notas`);
    return shown === total ? notes(total) : `${shown.toLocaleString("pt-BR")} de ${notes(total)}`;
  },
  noMatch: "Nenhuma nota com esse filtro.",
  clearFilter: "Limpar filtro",

  noDestinationTitle: "Suas notas vão aparecer aqui",
  noDestinationText:
    "Escolha a pasta onde eu guardo suas notas e elas ficam listadas aqui. Se preferir, abra um arquivo direto.",
  chooseDestination: "Escolher pasta",
  emptyTitle: "Nenhuma nota por enquanto",
  emptyText: "Converta um PDF e a nota aparece aqui. Também dá para abrir um .md que você já tem.",
  convert: "Converter um PDF",
  listError: "Não consegui listar suas notas.",
  retry: "Tentar de novo",

  dropActive: "Pode soltar que eu abro!",

  backToNotes: "Notas",
  back: "Voltar",
  backHint: "Voltar à nota anterior",
  openFullScreen: "Abrir em tela cheia",
  closePanel: "Fechar painel",
  copyMarkdown: "Copiar Markdown",
  copied: "Copiado",
  copyError: "Não consegui copiar a nota.",
  openInObsidian: "Abrir no Obsidian",
  obsidianError: "Não consegui abrir no Obsidian.",
  pickError: "Não consegui abrir a janela de arquivos.",
  linkError: "Não consegui abrir esse link.",
  linkMissing: "Não achei essa nota por aqui.",

  outline: "Nesta nota",
  moreProperties: "Mais detalhes",
  fewerProperties: "Menos detalhes",
  emptyNote: "Esta nota está vazia.",
  loadingNote: "Abrindo a nota…",
  table: "Tabela",
  code: "Código",
  figure: "Figura",
  footnotes: "Notas de rodapé",
  looseFootnotes: "Notas de rodapé sem marca no texto",
  footnoteBack: "Voltar ao texto",

  imageMissing: "Não achei essa imagem",
  imageRemote: "Não carrego imagens da internet",
  imageLoading: "Carregando imagem…",

  renderErrorTitle: "Não consegui montar esta nota",
  renderErrorText: "Aqui está o texto dela, do jeito que foi escrito.",

  parsingSlowly: "Esta nota é grande ou complicada. Ainda estou montando…",
  showText: "Ver só o texto",
  showPage: "Montar a página",
  plainText: "Este é o texto da nota, do jeito que foi escrito.",
  slowTitle: "Esta nota demorou demais para montar",

  droppedNotes(count: number): string {
    return `Você soltou ${count} notas. Abri a primeira.`;
  },
} as const;

const PROPERTY_LABELS: Record<string, string> = {
  title: "Título",
  authors: "Autores",
  year: "Ano",
  doi: "DOI",
  keywords: "Palavras-chave",
  source: "PDF original",
  converted_at: "Convertido em",
  lang: "Idioma",
  pages: "Páginas",
  fonts: "Fontes",
  tags: "Tags",
  source_id: "Identificador do PDF",
};

export function propertyLabel(key: string): string {
  return PROPERTY_LABELS[key] ?? key;
}

export function noteErrorCopy(error: unknown): { title: string; text: string; detail?: string } {
  const { kind, detail } = (typeof error === "object" && error ? error : {}) as Partial<NoteError>;
  switch (kind) {
    case "notFound":
      return { title: "Não achei essa nota", text: "Ela pode ter sido movida, renomeada ou apagada." };
    case "notMarkdown":
      return { title: "Esse arquivo não é uma nota", text: "Eu leio arquivos .md e .markdown." };
    case "notText":
      return {
        title: "Não consegui ler o texto",
        text: "O arquivo não está em UTF-8. Salve de novo com essa codificação e eu abro.",
      };
    case "tooLarge":
      return { title: "Essa nota é grande demais", text: "Eu abro notas de até 20 MB." };
    default:
      return {
        title: "Não consegui abrir essa nota",
        text: "Tente de novo ou abra outro arquivo.",
        detail: detail ?? (typeof error === "string" ? error : undefined),
      };
  }
}
