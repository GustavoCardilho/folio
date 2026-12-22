import { useEffect, useRef } from "react";
import { AnimateIcon } from "@animate-ui/react/icons";
import { FileText } from "lucide-react";

import { openPdf, revealFile } from "@/api";
import { ExternalLink } from "@/components/animate-ui/icons/external-link";
import { FolderOpen } from "@/components/animate-ui/icons/folder-open";
import { X } from "@/components/animate-ui/icons/x";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { useFolio } from "@/folio/folio";
import { splitPath } from "@/tools/merge-pdf/list";

export interface PdfPanelProps {
  path: string;
  page?: number;
  onClose: () => void;
}

/**
 * Temporary placeholder for `kind: "pdf"` in the side panel until the built-in
 * MuPDF viewer lands. Lets the user open the PDF in the system viewer or folder.
 */
export function PdfPanel({ path, page, onClose }: PdfPanelProps) {
  const { say, playSound } = useFolio();
  const rootRef = useRef<HTMLDivElement>(null);
  const { fileName, folder } = splitPath(path);

  useEffect(() => {
    rootRef.current?.focus({ preventScroll: true });
  }, [path]);

  async function handleOpenSystem() {
    playSound("click");
    try {
      await openPdf(path);
    } catch (err) {
      say({
        tone: "error",
        text: "Não consegui abrir esse PDF no visualizador do sistema.",
        detail: err instanceof Error ? err.message : String(err),
      });
    }
  }

  async function handleReveal() {
    playSound("click");
    try {
      await revealFile(path);
    } catch (err) {
      say({
        tone: "error",
        text: "Não consegui abrir a pasta desse arquivo.",
        detail: err instanceof Error ? err.message : String(err),
      });
    }
  }

  return (
    <div
      ref={rootRef}
      tabIndex={-1}
      data-testid="pdf-panel"
      className="flex h-full flex-col bg-background outline-none"
    >
      <header className="flex h-13 shrink-0 items-center gap-2 border-b border-border/60 px-3">
        <FileText className="size-4 shrink-0 text-primary" aria-hidden="true" />
        <span className="min-w-0 flex-1 truncate text-[13px] font-medium" title={path}>
          {fileName || path}
        </span>
        {page !== undefined ? (
          <Badge variant="secondary" className="shrink-0 tabular-nums">
            Pág. {page}
          </Badge>
        ) : null}
        <AnimateIcon animateOnHover asChild>
          <Button
            type="button"
            variant="ghost"
            size="icon-sm"
            className="shrink-0 text-muted-foreground"
            aria-label="Fechar painel"
            title="Fechar painel (Esc)"
            onClick={onClose}
          >
            <X />
          </Button>
        </AnimateIcon>
      </header>

      <div className="flex flex-1 flex-col items-center justify-center overflow-y-auto px-6 py-10 text-center">
        <span className="mb-4 grid size-14 place-items-center rounded-2xl bg-primary/10 text-primary">
          <FileText className="size-7" aria-hidden="true" />
        </span>
        <h2 className="font-heading text-xl font-semibold tracking-tight text-balance">
          {fileName || "PDF pronto"}
        </h2>
        {folder ? (
          <p className="mt-1 max-w-full truncate font-mono text-xs text-muted-foreground" title={path}>
            {folder}
          </p>
        ) : null}
        <p className="mt-3 max-w-sm text-sm text-pretty text-muted-foreground">
          O visualizador de PDF aqui dentro chega já já. Enquanto isso, você pode abrir o arquivo
          direto no seu sistema.
        </p>

        <div className="mt-6 flex flex-wrap items-center justify-center gap-2">
          <AnimateIcon animateOnHover asChild>
            <Button type="button" onClick={() => void handleOpenSystem()}>
              <ExternalLink />
              Abrir no sistema
            </Button>
          </AnimateIcon>
          <AnimateIcon animateOnHover asChild>
            <Button type="button" variant="outline" onClick={() => void handleReveal()}>
              <FolderOpen />
              Mostrar na pasta
            </Button>
          </AnimateIcon>
        </div>
      </div>
    </div>
  );
}
