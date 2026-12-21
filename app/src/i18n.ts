/**
 * All user-facing UI strings (Brazilian Portuguese).
 *
 * Kept in a single module so translating the interface to another language
 * only requires swapping this dictionary.
 */

export const strings = {
  appName: "Folio",

  onboarding: {
    heading: "Escolha seu cofre do Obsidian",
    description:
      "O Folio converte artigos acadêmicos em PDF digital em notas Markdown editáveis, preservando estrutura, ênfase e figuras.",
    folderLabel: "Subpasta dentro do cofre",
    folderPlaceholder: "Articles",
    folderHint: "As notas convertidas serão salvas em <cofre>/<subpasta>/.",
    pickVaultButton: "Escolher pasta do cofre",
    configLocationHint: "Salvo em ~/.config/folio/config.toml",
  },

  header: {
    vaultLabel: "Cofre",
    folderLabel: "Subpasta",
    folderPlaceholder: "Articles",
    changeVaultButton: "Alterar cofre",
  },

  dropzone: {
    idleTitle: "Arraste arquivos PDF aqui",
    activeTitle: "Solte os arquivos PDF para converter",
    subtitle: "Apenas PDFs digitais (não escaneados). Até 2 arquivos são processados por vez.",
    chooseFilesButton: "Escolher arquivos",
  },

  options: {
    groupLabel: "Opções de conversão",
    keepAlignment: "Manter alinhamento",
    noImages: "Pular imagens",
    overwrite: "Sobrescrever existentes",
  },

  queue: {
    clearFinishedButton: "Limpar concluídos",
    openInObsidianButton: "Abrir no Obsidian",
    retryButton: "Tentar novamente",
    skippedHint: "Nota já existia no destino",
    warningsLabel: "Avisos",
    status: {
      queued: "Na fila",
      converting: "Convertendo…",
      written: "Salvo",
      skipped: "Ignorado",
      error: "Erro",
    },
    fileCount(count: number): string {
      return count === 1 ? "1 arquivo" : `${count} arquivos`;
    },
    activeCount(count: number): string {
      return count === 1 ? "1 em andamento" : `${count} em andamento`;
    },
    figureCount(count: number): string {
      if (count === 0) return "0 figuras";
      return count === 1 ? "1 figura" : `${count} figuras`;
    },
  },

  dialogs: {
    pickVaultTitle: "Escolher pasta do cofre do Obsidian",
    pickPdfsTitle: "Escolher artigos em PDF",
    pdfFilterName: "Arquivos PDF",
  },

  notices: {
    ignoredNonPdf(count: number): string {
      return count === 1
        ? "1 arquivo ignorado por não ser PDF."
        : `${count} arquivos ignorados por não serem PDF.`;
    },
    noPdfDropped: "Nenhum arquivo PDF encontrado na seleção.",
    loadConfigError: "Não foi possível carregar a configuração:",
    saveConfigError: "Não foi possível salvar a configuração:",
    convertError: "Não foi possível iniciar a conversão:",
    openObsidianError: "Não foi possível abrir no Obsidian:",
    dismissButton: "Fechar",
  },
} as const;
