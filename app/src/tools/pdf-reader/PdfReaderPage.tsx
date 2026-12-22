import { useCallback, useState } from "react";
import { AnimateIcon } from "@animate-ui/react/icons";
import { Clock, FileText, Trash2 } from "lucide-react";

import { pickSinglePdfFile } from "@/api";
import { useIncomingFiles } from "@/app/navigation";
import { BookOpen } from "@/components/animate-ui/icons/book-open";
import { X } from "@/components/animate-ui/icons/x";
import { Button } from "@/components/ui/button";
import { useChatActions } from "@/folio/chat";
import { useFolio } from "@/folio/folio";
import { copy as mergeCopy } from "@/tools/merge-pdf/copy";
import { PdfDropZone, usePdfFileDrop } from "@/tools/pdf-tool/PdfFilePicker";
import { PdfViewer } from "./PdfViewer";
import { PDF_READER_TOOL_ID, usePdfReader } from "./reader";

/** Full-page Leitor de PDF: recents/open/drop screen or the active `PdfViewer`. */
export function PdfReaderPage() {
  const { active, recents, setActivePdf, closePdf, removeRecent, clearRecents } = usePdfReader();
  const { reportVisiblePage } = useChatActions();
  const { say, playSound } = useFolio();
  const [isDragging, setIsDragging] = useState(false);

  useIncomingFiles(PDF_READER_TOOL_ID, (files) => {
    if (files[0]) setActivePdf(files[0]);
  });

  usePdfFileDrop(
    (path) => setActivePdf(path),
    setIsDragging,
    false,
  );

  const handleOpenOther = useCallback(async () => {
    playSound("click");
    try {
      const path = await pickSinglePdfFile("Abrir PDF");
      if (path) setActivePdf(path);
    } catch (err) {
      say({
        tone: "error",
        text: "Não consegui abrir a janela de arquivos.",
        detail: err instanceof Error ? err.message : String(err),
      });
    }
  }, [playSound, say, setActivePdf]);

  return (
    <div className="relative min-h-full">
      {active ? (
        <PdfViewer
          key={`${active.path}#${active.seq}`}
          path={active.path}
          initialPage={active.page}
          variant="page"
          onPageChange={reportVisiblePage}
          onBack={closePdf}
          onOpenOther={() => void handleOpenOther()}
        />
      ) : (
        <div className="mx-auto flex w-full max-w-3xl flex-col gap-6 px-6 pt-12 pb-28 sm:px-10 sm:pt-14 sm:pb-32">
          <header className="flex flex-col gap-3">
            <AnimateIcon animateOnHover asChild>
              <span className="grid size-14 place-items-center rounded-2xl bg-primary/10 text-primary">
                <BookOpen size={28} />
              </span>
            </AnimateIcon>
            <h1 className="font-heading text-4xl font-semibold tracking-tight">Leitor de PDF</h1>
            <p className="text-muted-foreground">
              Abra seus PDFs aqui mesmo, com busca rápida, zoom e seleção de texto.
            </p>
          </header>

          <PdfDropZone
            isDragging={isDragging}
            onPickFile={(path) => setActivePdf(path)}
            title="Arraste um PDF para ler"
            subtitle="Também abre arquivos protegidos por senha — a senha fica só na memória enquanto você lê."
            buttonLabel="Abrir PDF"
          />

          {recents.length > 0 ? (
            <section aria-label="PDFs recentes" className="flex flex-col gap-3">
              <div className="flex items-center justify-between gap-2">
                <h2 className="flex items-center gap-1.5 text-sm font-semibold text-muted-foreground">
                  <Clock className="size-4" aria-hidden="true" />
                  Abertos recentemente
                </h2>
                <Button
                  type="button"
                  variant="ghost"
                  size="xs"
                  className="text-muted-foreground"
                  onClick={() => {
                    playSound("click");
                    clearRecents();
                  }}
                >
                  <Trash2 className="size-3.5" aria-hidden="true" />
                  Limpar histórico
                </Button>
              </div>

              <ul className="flex flex-col gap-2">
                {recents.map((item) => (
                  <li
                    key={item.path}
                    className="group flex items-center gap-2 rounded-xl border bg-card px-3 py-2.5 transition-colors hover:border-foreground/15 hover:bg-accent/40"
                  >
                    <button
                      type="button"
                      onClick={() => {
                        playSound("click");
                        setActivePdf(item.path);
                      }}
                      className="flex min-w-0 flex-1 items-center gap-3 text-left outline-none focus-visible:ring-2 focus-visible:ring-ring"
                    >
                      <span className="grid size-9 shrink-0 place-items-center rounded-lg bg-primary/10 text-primary">
                        <FileText className="size-4" aria-hidden="true" />
                      </span>
                      <span className="min-w-0 flex-1">
                        <span className="block truncate text-sm font-medium" title={item.path}>
                          {item.fileName}
                        </span>
                        <span className="block truncate text-xs text-muted-foreground tabular-nums">
                          {mergeCopy.pageCount(item.pages)}
                          {item.folder ? ` · ${item.folder}` : ""}
                        </span>
                      </span>
                    </button>
                    <Button
                      type="button"
                      variant="ghost"
                      size="icon-xs"
                      aria-label={`Remover ${item.fileName} dos recentes`}
                      className="shrink-0 text-muted-foreground opacity-70 hover:opacity-100"
                      onClick={() => removeRecent(item.path)}
                    >
                      <X size={14} />
                    </Button>
                  </li>
                ))}
              </ul>
            </section>
          ) : null}
        </div>
      )}

      {isDragging && active ? (
        <div className="pointer-events-none absolute inset-3 z-20 grid place-items-center rounded-2xl border-2 border-dashed border-primary bg-background/85">
          <p className="font-heading text-2xl font-medium tracking-tight">
            Solte para abrir este PDF
          </p>
        </div>
      ) : null}
    </div>
  );
}
