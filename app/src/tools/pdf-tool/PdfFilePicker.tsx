import { useEffect, useRef, type ReactNode } from "react";
import { useIsPresent } from "motion/react";
import { AnimateIcon } from "@animate-ui/react/icons";
import { FileText, Lock, RefreshCw } from "lucide-react";

import { claimFileDrops, pickSinglePdfFile } from "@/api";
import { FolderOpen } from "@/components/animate-ui/icons/folder-open";
import { Upload } from "@/components/animate-ui/icons/upload";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { useFolio } from "@/folio/folio";
import { cn } from "@/lib/utils";
import { copy as mergeCopy, formatBytes } from "@/tools/merge-pdf/copy";
import { splitPath } from "@/tools/merge-pdf/list";
import { isPdfPath } from "./errors";

export interface PdfDropZoneProps {
  isDragging: boolean;
  onPickFile: (path: string) => void;
  title?: string;
  subtitle?: string;
  buttonLabel?: string;
  disabled?: boolean;
  focusTrigger?: number;
  children?: ReactNode;
  className?: string;
}

/** Single-PDF drop target + file picker button used as the empty state of PDF tools. */
export function PdfDropZone({
  isDragging,
  onPickFile,
  title = "Arraste um PDF para cá",
  subtitle = "O arquivo original não é alterado — o Folio sempre salva uma cópia nova.",
  buttonLabel = "Escolher PDF",
  disabled = false,
  focusTrigger = 0,
  children,
  className,
}: PdfDropZoneProps) {
  const { say, playSound } = useFolio();
  const buttonRef = useRef<HTMLButtonElement>(null);

  useEffect(() => {
    if (focusTrigger > 0) {
      buttonRef.current?.focus();
    }
  }, [focusTrigger]);

  async function handleChoose() {
    if (disabled) return;
    playSound("click");
    try {
      const path = await pickSinglePdfFile();
      if (path) onPickFile(path);
    } catch (err) {
      say({
        tone: "error",
        text: "Não consegui abrir a janela de arquivos.",
        detail: err instanceof Error ? err.message : String(err),
      });
    }
  }

  return (
    <div
      data-testid="pdf-drop-zone"
      className={cn(
        "flex flex-col items-center justify-center gap-4 rounded-2xl border-2 border-dashed bg-card/60 px-6 py-12 text-center transition-colors",
        isDragging
          ? "border-primary bg-primary/[0.06]"
          : "border-border hover:border-foreground/20",
        className,
      )}
    >
      <AnimateIcon animateOnHover asChild>
        <span className="grid size-14 place-items-center rounded-2xl bg-primary/10 text-primary">
          <Upload size={26} />
        </span>
      </AnimateIcon>
      <div className="flex max-w-md flex-col gap-1">
        <p className="font-heading text-xl font-semibold tracking-tight">
          {isDragging ? "Pode soltar o PDF!" : title}
        </p>
        <p className="text-sm text-pretty text-muted-foreground">{subtitle}</p>
      </div>
      <div className="flex flex-wrap items-center justify-center gap-2">
        <AnimateIcon animateOnHover asChild>
          <Button
            ref={buttonRef}
            type="button"
            disabled={disabled}
            onClick={() => void handleChoose()}
          >
            <FolderOpen />
            {buttonLabel}
          </Button>
        </AnimateIcon>
        {children}
      </div>
    </div>
  );
}

export interface PdfFileBarProps {
  path: string;
  pages?: number | null;
  bytes?: number | null;
  locked?: boolean;
  busy?: boolean;
  onChangeFile: (path: string) => void;
  onClear?: () => void;
  extra?: ReactNode;
}

/** Compact summary bar for the active PDF with a button to pick another file. */
export function PdfFileBar({
  path,
  pages,
  bytes,
  locked = false,
  busy = false,
  onChangeFile,
  onClear,
  extra,
}: PdfFileBarProps) {
  const { say, playSound } = useFolio();
  const { fileName, folder } = splitPath(path);

  async function handleReplace() {
    if (busy) return;
    playSound("click");
    try {
      const next = await pickSinglePdfFile();
      if (next) onChangeFile(next);
    } catch (err) {
      say({
        tone: "error",
        text: "Não consegui abrir a janela de arquivos.",
        detail: err instanceof Error ? err.message : String(err),
      });
    }
  }

  const metaParts: string[] = [];
  if (pages !== null && pages !== undefined) metaParts.push(mergeCopy.pageCount(pages));
  if (bytes !== null && bytes !== undefined && bytes > 0) metaParts.push(formatBytes(bytes));
  if (folder) metaParts.push(folder);

  return (
    <div
      data-testid="pdf-file-bar"
      className="flex flex-wrap items-center gap-3 rounded-xl border bg-card px-4 py-3 shadow-xs"
    >
      <span
        aria-hidden="true"
        className="grid size-10 shrink-0 place-items-center rounded-lg bg-primary/10 text-primary"
      >
        <FileText className="size-5" />
      </span>

      <div className="min-w-0 flex-1">
        <div className="flex items-center gap-2">
          <span className="truncate text-sm font-semibold" title={path}>
            {fileName || path}
          </span>
          {locked ? (
            <Badge variant="secondary" className="shrink-0 gap-1 text-[11px]">
              <Lock className="size-3" aria-hidden="true" />
              Protegido
            </Badge>
          ) : null}
        </div>
        {metaParts.length > 0 ? (
          <p className="truncate text-xs text-muted-foreground tabular-nums" title={path}>
            {metaParts.join(" · ")}
          </p>
        ) : null}
      </div>

      <div className="flex shrink-0 items-center gap-1.5">
        {extra}
        <Button
          type="button"
          variant="outline"
          size="sm"
          disabled={busy}
          onClick={() => void handleReplace()}
        >
          <RefreshCw className="size-3.5" aria-hidden="true" />
          Trocar PDF
        </Button>
        {onClear ? (
          <Button type="button" variant="ghost" size="sm" disabled={busy} onClick={onClear}>
            Limpar
          </Button>
        ) : null}
      </div>
    </div>
  );
}

/** Claim native file drops for `.pdf` files while a single-PDF tool page is active. */
export function usePdfFileDrop(
  onDropPdf: (path: string) => void,
  onDragChange: (dragging: boolean) => void,
  disabled = false,
): void {
  const { say, playSound } = useFolio();
  const dropRef = useRef(onDropPdf);
  dropRef.current = onDropPdf;
  const dragRef = useRef(onDragChange);
  dragRef.current = onDragChange;

  // A page on its way out must not take files meant for the next one.
  const isPresent = useIsPresent();

  useEffect(() => {
    if (!isPresent) return;
    if (disabled) {
      dragRef.current(false);
      return claimFileDrops({
        accepts: isPdfPath,
        onDragStateChange: () => {},
        onDrop: () => {
          say({ tone: "info", text: "Deixe eu terminar este PDF primeiro. Depois solte de novo." });
        },
      });
    }
    return claimFileDrops({
      accepts: isPdfPath,
      onDragStateChange: (dragging) => dragRef.current(dragging),
      onDrop: (paths) => {
        const pdf = paths.find(isPdfPath);
        if (!pdf) return;
        playSound("drop");
        dropRef.current(pdf);
        if (paths.length > 1) {
          say({
            tone: "info",
            text: "Abri o primeiro PDF que você soltou. Essa ferramenta trabalha com um arquivo por vez.",
            sound: false,
          });
        }
      },
    });
  }, [disabled, isPresent, playSound, say]);
}
