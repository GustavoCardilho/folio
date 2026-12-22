import { useCallback, useEffect, useMemo, useRef, useState, type MouseEvent } from "react";
import { AnimateIcon } from "@animate-ui/react/icons";
import { CircleAlert, FileText, RotateCcw, RotateCw as RotateCwLucide } from "lucide-react";

import {
  cancelPdfTool,
  onEditProgress,
  pdfInfo,
  pdfViewClose,
  pdfViewOpen,
  pickSavePdfPath,
  revealFile,
  rotatePdf,
} from "@/api";
import { useIncomingFiles, useNavigation, useWorkInProgress } from "@/app/navigation";
import { FolderOpen } from "@/components/animate-ui/icons/folder-open";
import { LayoutGrid } from "@/components/animate-ui/icons/layout-grid";
import { RotateCw } from "@/components/animate-ui/icons/rotate-cw";
import { SuccessCard, type SuccessCardAction, type SuccessCardFact } from "@/components/SuccessCard";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Progress } from "@/components/ui/progress";
import { useFolio } from "@/folio/folio";
import { cn } from "@/lib/utils";
import { usePanel } from "@/panel/panel";
import { usePreferences } from "@/settings/preferences";
import { copy as mergeCopy, formatBytes, formatCount } from "@/tools/merge-pdf/copy";
import { resolveSavePdfPath, splitPath } from "@/tools/merge-pdf/list";
import {
  formatPdfToolError,
  parsePdfToolError,
  signedInputWarning,
  suggestToolOutputPath,
} from "@/tools/pdf-tool/errors";
import { PasswordPrompt } from "@/tools/pdf-tool/PasswordPrompt";
import { PdfDropZone, PdfFileBar, usePdfFileDrop } from "@/tools/pdf-tool/PdfFilePicker";
import { PdfThumbnailGrid, type ThumbnailBadge } from "@/tools/pdf-tool/PdfThumbnailGrid";
import { PdfToolShell } from "@/tools/pdf-tool/PdfToolShell";
import { SignedWarning } from "@/tools/pdf-tool/SignedWarning";
import type {
  EditProgress,
  EditReport,
  PdfToolError,
  PdfViewInfo,
  Turn,
} from "@/tools/pdf-tool/types";
import { formatPagesAsRanges } from "@/tools/split-pdf/logic";

export const ROTATE_TOOL_ID = "rotate-pdf";

const TURN_OPTIONS: { id: Turn; label: string; badge: string; degrees: number }[] = [
  { id: "right", label: "90° à direita", badge: "+90°", degrees: 90 },
  { id: "half", label: "180°", badge: "180°", degrees: 180 },
  { id: "left", label: "90° à esquerda", badge: "-90°", degrees: 270 },
];

type LoadState =
  | { status: "empty" }
  | { status: "loading"; path: string }
  | { status: "locked"; path: string; error: string | null; submitting: boolean }
  | { status: "error"; path: string; error: PdfToolError }
  | { status: "ready"; info: PdfViewInfo; locked: boolean; signed: boolean };

/** Girar PDF: thumbnails turn immediately on screen; all pages or the current selection. */
export function RotatePdfPage() {
  const { say, playSound } = useFolio();
  const { openDocument } = usePanel();
  const { openTool } = useNavigation();
  const { preferences, setToolOption } = usePreferences();

  const scope = preferences.toolOptions.rotate.scope;
  const turn = preferences.toolOptions.rotate.turn;

  const [loadState, setLoadState] = useState<LoadState>({ status: "empty" });
  const [isDragging, setIsDragging] = useState(false);
  const [focusDropSeq, setFocusDropSeq] = useState(0);
  const [selectedPages, setSelectedPages] = useState<Set<number>>(() => new Set());

  const [running, setRunning] = useState(false);
  const [cancelling, setCancelling] = useState(false);
  const [progress, setProgress] = useState<EditProgress | null>(null);
  const [result, setResult] = useState<EditReport | null>(null);
  const [shouldFocusResult, setShouldFocusResult] = useState(false);

  const docIdRef = useRef<string | null>(null);
  const passwordRef = useRef<string | null>(null);
  const lastClickedRef = useRef<number | null>(null);
  const runningRef = useRef(false);
  const startedFromButtonRef = useRef(false);

  const closeActiveDoc = useCallback(() => {
    const id = docIdRef.current;
    docIdRef.current = null;
    if (id) void pdfViewClose(id).catch(() => {});
  }, []);

  const wipeSecret = useCallback(() => {
    passwordRef.current = null;
  }, []);

  useEffect(() => {
    return () => {
      closeActiveDoc();
      wipeSecret();
    };
  }, [closeActiveDoc, wipeSecret]);

  useEffect(() => {
    let unlisten: (() => void) | undefined;
    let cancelled = false;
    onEditProgress((ev) => {
      if (!runningRef.current) return;
      setProgress(ev);
    })
      .then((fn) => (cancelled ? fn() : (unlisten = fn)))
      .catch(() => {});
    return () => {
      cancelled = true;
      unlisten?.();
    };
  }, []);

  const openFile = useCallback(
    async (path: string, password: string | null = null, isRetry = false) => {
      if (runningRef.current) return;
      if (isRetry) {
        setLoadState((prev) =>
          prev.status === "locked" ? { ...prev, submitting: true, error: null } : prev,
        );
      } else {
        closeActiveDoc();
        wipeSecret();
        setResult(null);
        setShouldFocusResult(false);
        setSelectedPages(new Set());
        lastClickedRef.current = null;
        setLoadState({ status: "loading", path });
      }

      try {
        const [viewInfo, meta] = await Promise.all([
          pdfViewOpen(path, password),
          pdfInfo(path, password).catch(() => null),
        ]);
        closeActiveDoc();
        docIdRef.current = viewInfo.id;
        passwordRef.current = password;
        setLoadState({
          status: "ready",
          info: viewInfo,
          locked: password !== null,
          signed: meta?.signed === true,
        });
      } catch (err) {
        const parsed = parsePdfToolError(err);
        if (parsed.code === "encrypted") {
          setLoadState({ status: "locked", path, error: null, submitting: false });
          return;
        }
        if (parsed.code === "wrong_password") {
          setLoadState({
            status: "locked",
            path,
            error: "Senha incorreta. Tente de novo.",
            submitting: false,
          });
          return;
        }
        setLoadState({ status: "error", path, error: parsed });
      }
    },
    [closeActiveDoc, wipeSecret],
  );

  useIncomingFiles(ROTATE_TOOL_ID, (files) => {
    if (files[0]) void openFile(files[0]);
  });

  useWorkInProgress((loadState.status !== "empty" && !result) || running);

  usePdfFileDrop((path) => void openFile(path), setIsDragging, running);

  const resetTool = () => {
    closeActiveDoc();
    wipeSecret();
    setResult(null);
    setShouldFocusResult(false);
    setSelectedPages(new Set());
    setLoadState({ status: "empty" });
    setFocusDropSeq((n) => n + 1);
  };

  const activeInfo = loadState.status === "ready" ? loadState.info : null;
  const turnOption = TURN_OPTIONS.find((opt) => opt.id === turn) ?? TURN_OPTIONS[0];

  const handleThumbnailClick = useCallback(
    (page: number, event: MouseEvent<HTMLButtonElement>) => {
      if (!activeInfo || running) return;
      playSound("click");
      if (scope === "all") {
        setToolOption("rotate", { scope: "selected" });
        setSelectedPages(new Set([page]));
        lastClickedRef.current = page;
        return;
      }

      setSelectedPages((prev) => {
        const next = new Set(prev);
        if (event.shiftKey && lastClickedRef.current !== null) {
          const lo = Math.min(lastClickedRef.current, page);
          const hi = Math.max(lastClickedRef.current, page);
          for (let p = lo; p <= hi; p += 1) next.add(p);
        } else if (next.has(page)) {
          next.delete(page);
        } else {
          next.add(page);
        }
        return next;
      });
      lastClickedRef.current = page;
    },
    [activeInfo, playSound, running, scope, setToolOption],
  );

  const { pageRotations, pageBadges, highlightedPages } = useMemo(() => {
    const rotations = new Map<number, number>();
    const badges = new Map<number, ThumbnailBadge>();
    const highlighted = new Set<number>();
    if (!activeInfo) return { pageRotations: rotations, pageBadges: badges, highlightedPages: highlighted };

    const count = activeInfo.pages.length;
    if (scope === "all") {
      for (let p = 1; p <= count; p += 1) {
        rotations.set(p, turnOption.degrees);
        badges.set(p, { label: turnOption.badge, tone: "part-1" });
      }
    } else {
      for (const p of selectedPages) {
        if (p >= 1 && p <= count) {
          highlighted.add(p);
          rotations.set(p, turnOption.degrees);
          badges.set(p, { label: turnOption.badge, tone: "part-1" });
        }
      }
    }
    return { pageRotations: rotations, pageBadges: badges, highlightedPages: highlighted };
  }, [activeInfo, scope, selectedPages, turnOption.badge, turnOption.degrees]);

  const affectedCount =
    !activeInfo ? 0 : scope === "all" ? activeInfo.pages.length : highlightedPages.size;

  const handleSave = async () => {
    if (!activeInfo || runningRef.current || affectedCount === 0) return;

    startedFromButtonRef.current = true;
    const suggested = suggestToolOutputPath(activeInfo.path, "girado");
    let output: string | null;
    try {
      output = await resolveSavePdfPath(suggested, (defaultPath) =>
        pickSavePdfPath(defaultPath, "Salvar PDF girado"),
      );
    } catch (err) {
      startedFromButtonRef.current = false;
      say({
        tone: "error",
        text: "Não consegui abrir a janela para escolher onde salvar.",
        detail: err instanceof Error ? err.message : String(err),
      });
      return;
    }

    if (!output) {
      startedFromButtonRef.current = false;
      return;
    }

    runningRef.current = true;
    setRunning(true);
    setCancelling(false);
    setProgress(null);

    try {
      const pagesParam = scope === "all" ? null : formatPagesAsRanges(highlightedPages);
      const report = await rotatePdf({
        input: activeInfo.path,
        password: passwordRef.current,
        pages: pagesParam,
        turn,
        output,
        replace: true,
      });
      setShouldFocusResult(startedFromButtonRef.current);
      setResult(report);
      closeActiveDoc();
      wipeSecret();
      playSound("success");
      if (report.signedInput) {
        say({ tone: "warning", text: signedInputWarning(activeInfo.path) });
      }
    } catch (err) {
      const parsed = parsePdfToolError(err);
      const msg = formatPdfToolError(parsed);
      say({ tone: msg.tone, text: msg.text, detail: msg.detail });
    } finally {
      runningRef.current = false;
      startedFromButtonRef.current = false;
      setRunning(false);
      setCancelling(false);
      setProgress(null);
    }
  };

  const handleCancel = async () => {
    if (!runningRef.current || cancelling) return;
    setCancelling(true);
    try {
      await cancelPdfTool();
    } catch (err) {
      setCancelling(false);
      say({
        tone: "error",
        text: "Não consegui cancelar a operação.",
        detail: err instanceof Error ? err.message : String(err),
      });
    }
  };

  const renderSuccess = () => {
    if (!result) return null;
    const { fileName, folder } = splitPath(result.output);
    const facts: SuccessCardFact[] = [
      { value: mergeCopy.pageCount(result.pages) },
      { value: formatBytes(result.bytes) },
    ];
    if (folder) facts.push({ label: "Pasta", value: folder, title: result.output });
    if (result.signedInput) facts.push({ value: "Assinatura digital não preservada" });

    const secondaryActions: SuccessCardAction[] = [
      {
        label: "Mostrar na pasta",
        icon: FolderOpen,
        onClick: () => {
          playSound("click");
          void revealFile(result.output).catch((err) =>
            say({
              tone: "error",
              text: "Não consegui abrir a pasta do arquivo.",
              detail: err instanceof Error ? err.message : String(err),
            }),
          );
        },
      },
      {
        label: "Organizar PDF",
        icon: LayoutGrid,
        onClick: () => {
          playSound("click");
          openTool("organize-pdf", [result.output]);
        },
      },
      {
        label: "Girar outro",
        icon: RotateCw,
        onClick: () => {
          playSound("click");
          resetTool();
        },
      },
    ];

    return (
      <SuccessCard
        tone="success"
        title="Pronto! PDF girado e salvo"
        description={fileName || result.output}
        facts={facts}
        primaryAction={{
          label: "Ver PDF",
          icon: FileText,
          onClick: () => {
            playSound("click");
            openDocument({ kind: "pdf", path: result.output });
          },
        }}
        secondaryActions={secondaryActions}
        autoFocus={shouldFocusResult}
      />
    );
  };

  const progressPercent =
    progress && progress.total > 0 ? Math.round((progress.done / progress.total) * 100) : 0;

  return (
    <PdfToolShell
      icon={RotateCw}
      title="Girar PDF"
      description="Gire todas as páginas ou só as selecionadas e veja o resultado na hora. O original fica intacto."
      layout={result || loadState.status !== "ready" ? "stack" : "grid"}
      fileBar={
        !result && loadState.status === "ready" ? (
          <PdfFileBar
            path={loadState.info.path}
            pages={loadState.info.pages.length}
            bytes={loadState.info.bytes}
            locked={loadState.locked}
            busy={running}
            onChangeFile={(next) => void openFile(next)}
            onClear={resetTool}
          />
        ) : !result && (loadState.status === "locked" || loadState.status === "error") ? (
          <PdfFileBar
            path={loadState.path}
            busy={running}
            onChangeFile={(next) => void openFile(next)}
            onClear={resetTool}
          />
        ) : null
      }
    >
      {result ? (
        renderSuccess()
      ) : loadState.status === "empty" ? (
        <PdfDropZone
          isDragging={isDragging}
          onPickFile={(path) => void openFile(path)}
          title="Arraste o PDF que você quer girar"
          subtitle="As miniaturas giram na hora na tela; só quando você salvar o Folio cria o novo PDF."
          focusTrigger={focusDropSeq}
        />
      ) : loadState.status === "loading" ? (
        <div className="rounded-2xl border bg-card p-8 text-center text-sm text-muted-foreground">
          Lendo o PDF…
        </div>
      ) : loadState.status === "locked" ? (
        <div className="flex justify-center py-2">
          <PasswordPrompt
            mode="locked"
            fileName={splitPath(loadState.path).fileName || loadState.path}
            error={loadState.error}
            busy={loadState.submitting}
            description="Esse PDF pede senha. O arquivo salvo continua protegido com essa mesma senha."
            submitLabel="Desbloquear para girar"
            onSubmit={(pwd) => openFile(loadState.path, pwd, true)}
            onCancel={resetTool}
          />
        </div>
      ) : loadState.status === "error" ? (
        <div className="flex flex-col items-center gap-3 rounded-2xl border border-destructive/30 bg-destructive/[0.05] p-6 text-center">
          <CircleAlert className="size-6 text-destructive" aria-hidden="true" />
          <p className="text-sm font-medium">{formatPdfToolError(loadState.error).text}</p>
          <Button type="button" variant="outline" size="sm" onClick={resetTool}>
            Escolher outro PDF
          </Button>
        </div>
      ) : (
        <>
          {loadState.signed ? <SignedWarning /> : null}

          {/* Controls bar */}
          <section className="flex flex-wrap items-center justify-between gap-4 rounded-2xl border bg-card p-4 shadow-xs">
            <div className="flex flex-wrap items-center gap-2" role="radiogroup" aria-label="Quais páginas girar">
              <Button
                type="button"
                variant={scope === "all" ? "default" : "outline"}
                size="sm"
                role="radio"
                aria-checked={scope === "all"}
                disabled={running}
                data-testid="rotate-scope-all"
                onClick={() => {
                  playSound("click");
                  setToolOption("rotate", { scope: "all" });
                }}
              >
                Todas as páginas ({formatCount(loadState.info.pages.length)})
              </Button>
              <Button
                type="button"
                variant={scope === "selected" ? "default" : "outline"}
                size="sm"
                role="radio"
                aria-checked={scope === "selected"}
                disabled={running}
                data-testid="rotate-scope-selected"
                onClick={() => {
                  playSound("click");
                  setToolOption("rotate", { scope: "selected" });
                }}
              >
                Só as selecionadas
                {scope === "selected" ? (
                  <Badge variant="secondary" className="ml-1 tabular-nums">
                    {formatCount(highlightedPages.size)}
                  </Badge>
                ) : null}
              </Button>

              {scope === "selected" ? (
                <div className="flex items-center gap-1 pl-1">
                  <Button
                    type="button"
                    variant="ghost"
                    size="xs"
                    disabled={running}
                    onClick={() => {
                      const all = new Set<number>();
                      for (let p = 1; p <= loadState.info.pages.length; p += 1) all.add(p);
                      setSelectedPages(all);
                    }}
                  >
                    Marcar todas
                  </Button>
                  <Button
                    type="button"
                    variant="ghost"
                    size="xs"
                    disabled={running || selectedPages.size === 0}
                    onClick={() => setSelectedPages(new Set())}
                  >
                    Limpar
                  </Button>
                </div>
              ) : null}
            </div>

            <div className="flex flex-wrap items-center gap-1.5" role="radiogroup" aria-label="Ângulo de rotação">
              {TURN_OPTIONS.map((opt) => {
                const active = turn === opt.id;
                return (
                  <Button
                    key={opt.id}
                    type="button"
                    role="radio"
                    aria-checked={active}
                    variant={active ? "secondary" : "outline"}
                    size="sm"
                    disabled={running}
                    data-testid={`rotate-turn-${opt.id}`}
                    className={cn(active && "border-primary bg-primary/12 text-foreground ring-1 ring-primary/40")}
                    onClick={() => {
                      playSound("click");
                      setToolOption("rotate", { turn: opt.id });
                    }}
                  >
                    {opt.id === "left" ? (
                      <RotateCcw className="size-3.5" aria-hidden="true" />
                    ) : (
                      <RotateCwLucide className="size-3.5" aria-hidden="true" />
                    )}
                    {opt.label}
                  </Button>
                );
              })}
            </div>
          </section>

          {/* Virtualized thumbnail grid with instant visual rotation */}
          <div className="flex flex-col gap-2">
            <div className="flex flex-wrap items-center justify-between gap-2 text-xs text-muted-foreground">
              <span>
                {scope === "all"
                  ? "Clique em qualquer miniatura para girar só páginas específicas."
                  : "Clique para marcar ou desmarcar · Shift+clique seleciona um intervalo."}
              </span>
              <span className="tabular-nums">
                {affectedCount === 0
                  ? "Nenhuma página marcada"
                  : affectedCount === 1
                    ? `1 página será girada em ${turnOption.label}`
                    : `${formatCount(affectedCount)} páginas serão giradas em ${turnOption.label}`}
              </span>
            </div>

            <PdfThumbnailGrid
              docId={loadState.info.id}
              pages={loadState.info.pages}
              selectedPages={scope === "selected" ? highlightedPages : undefined}
              pageBadges={pageBadges}
              pageRotations={pageRotations}
              onPageClick={handleThumbnailClick}
              maxHeightClass="max-h-[560px]"
            />
          </div>

          {/* Save / progress footer */}
          <section className="flex flex-col gap-3 rounded-2xl border bg-card p-5 shadow-xs">
            {running ? (
              <div className="flex flex-col gap-2.5">
                <div className="flex items-center justify-between text-xs text-muted-foreground tabular-nums">
                  <span>
                    {progress?.phase === "saving"
                      ? "Salvando o PDF girado…"
                      : progress
                        ? `Girando páginas… ${formatCount(progress.done)} de ${formatCount(progress.total)}`
                        : "Preparando…"}
                  </span>
                  <span>{progressPercent}%</span>
                </div>
                <Progress value={progressPercent} />
                <div className="flex justify-end">
                  <Button
                    type="button"
                    variant="outline"
                    size="sm"
                    disabled={cancelling}
                    onClick={() => void handleCancel()}
                  >
                    {cancelling ? "Cancelando…" : "Cancelar"}
                  </Button>
                </div>
              </div>
            ) : (
              <div className="flex flex-wrap items-center justify-between gap-3">
                <span className="text-xs text-muted-foreground">
                  {affectedCount === 0
                    ? "Selecione pelo menos uma página acima para girar."
                    : "Vou pedir onde salvar a cópia girada."}
                </span>
                <AnimateIcon animateOnHover asChild>
                  <Button
                    type="button"
                    size="lg"
                    disabled={affectedCount === 0}
                    data-testid="rotate-submit-button"
                    onBlur={() => {
                      startedFromButtonRef.current = false;
                    }}
                    onClick={() => void handleSave()}
                  >
                    <RotateCw />
                    Salvar PDF girado
                  </Button>
                </AnimateIcon>
              </div>
            )}
          </section>
        </>
      )}
    </PdfToolShell>
  );
}
