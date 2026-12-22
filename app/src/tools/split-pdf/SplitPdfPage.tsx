import { useCallback, useEffect, useMemo, useRef, useState, type MouseEvent } from "react";
import { AnimateIcon } from "@animate-ui/react/icons";
import { CircleAlert, FileText, Lock, MessageCircle } from "lucide-react";

import {
  cancelPdfTool,
  onSplitProgress,
  pdfViewClose,
  pdfViewOpen,
  pickOutputFolder,
  planSplitPdf,
  revealFile,
  splitPdf,
} from "@/api";
import { useIncomingFiles, useNavigation } from "@/app/navigation";
import { useUnsavedWork } from "@/app/unsaved";
import { FolderOpen } from "@/components/animate-ui/icons/folder-open";
import { Layers } from "@/components/animate-ui/icons/layers";
import { Scissors } from "@/components/animate-ui/icons/scissors";
import { SuccessCard, type SuccessCardAction, type SuccessCardFact } from "@/components/SuccessCard";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import { Progress } from "@/components/ui/progress";
import { Switch } from "@/components/ui/switch";
import { useChat } from "@/folio/chat";
import { useFolio } from "@/folio/folio";
import { cn } from "@/lib/utils";
import { usePanel } from "@/panel/panel";
import { copy as mergeCopy, formatBytes, formatCount } from "@/tools/merge-pdf/copy";
import { splitPath } from "@/tools/merge-pdf/list";
import {
  formatPdfToolError,
  formatRangeError,
  parsePdfToolError,
  pdfStem,
  signedInputWarning,
} from "@/tools/pdf-tool/errors";
import { PasswordPrompt } from "@/tools/pdf-tool/PasswordPrompt";
import { PdfDropZone, PdfFileBar, usePdfFileDrop } from "@/tools/pdf-tool/PdfFilePicker";
import { PdfThumbnailGrid } from "@/tools/pdf-tool/PdfThumbnailGrid";
import { PdfToolShell } from "@/tools/pdf-tool/PdfToolShell";
import type {
  PdfToolError,
  PdfViewInfo,
  PlannedPart,
  SplitModeInput,
  SplitProgress,
  SplitReport,
} from "@/tools/pdf-tool/types";
import { findTool } from "@/tools/registry";
import { addSpanToRangeText, buildThumbnailHighlights, togglePageInRangeText } from "./logic";

export const SPLIT_TOOL_ID = "split-pdf";

type SplitMode = SplitModeInput["mode"];

const PREVIEW_LIST_CAP = 40;

const MODE_OPTIONS: { id: SplitMode; label: string; hint: string }[] = [
  { id: "ranges", label: "Por intervalos", hint: "Um PDF para cada intervalo (ex.: 1-3, 5, 8-)." },
  { id: "every", label: "A cada N páginas", hint: "Blocos seguidos com o mesmo tamanho." },
  { id: "eachPage", label: "Uma por página", hint: "Cada página vira um arquivo separado." },
  { id: "extract", label: "Extrair páginas", hint: "Um único PDF só com as páginas escolhidas." },
];

type LoadState =
  | { status: "empty" }
  | { status: "loading"; path: string }
  | { status: "locked"; path: string; error: string | null; submitting: boolean }
  | { status: "error"; path: string; error: PdfToolError }
  | { status: "ready"; info: PdfViewInfo; locked: boolean };

/** Dividir PDF: live `plan_split` preview, plain Portuguese range errors and clickable thumbnails. */
export function SplitPdfPage() {
  const { say, playSound } = useFolio();
  const { askFolioWithFile } = useChat();
  const { openDocument } = usePanel();
  const { openTool } = useNavigation();

  const [loadState, setLoadState] = useState<LoadState>({ status: "empty" });
  const [isDragging, setIsDragging] = useState(false);
  const [focusDropSeq, setFocusDropSeq] = useState(0);

  // Split options
  const [mode, setMode] = useState<SplitMode>("ranges");
  const [rangesText, setRangesText] = useState("1-");
  const [everyCount, setEveryCount] = useState("2");
  const [outDir, setOutDir] = useState("");
  const [replaceExisting, setReplaceExisting] = useState(false);

  // Live preview from `plan_split`
  const [planned, setPlanned] = useState<PlannedPart[]>([]);
  const [planError, setPlanError] = useState<string | null>(null);
  const [planning, setPlanning] = useState(false);

  // Job execution state
  const [running, setRunning] = useState(false);
  const [cancelling, setCancelling] = useState(false);
  const [progress, setProgress] = useState<SplitProgress | null>(null);
  const [result, setResult] = useState<SplitReport | null>(null);
  const [shouldFocusResult, setShouldFocusResult] = useState(false);

  const docIdRef = useRef<string | null>(null);
  // Ephemeral password ref — never stored in React state or preferences; wiped on close/unmount.
  const passwordRef = useRef<string | null>(null);
  const lastClickedPageRef = useRef<number | null>(null);
  const startedFromButtonRef = useRef(false);
  const runningRef = useRef(false);

  const closeActiveDoc = useCallback(() => {
    const id = docIdRef.current;
    docIdRef.current = null;
    if (id) void pdfViewClose(id).catch(() => {});
  }, []);

  const wipeSecret = useCallback(() => {
    passwordRef.current = null;
  }, []);

  // Cleanup open document handle and password ref on unmount.
  useEffect(() => {
    return () => {
      closeActiveDoc();
      wipeSecret();
    };
  }, [closeActiveDoc, wipeSecret]);

  // Listen to backend split progress events.
  useEffect(() => {
    let unlisten: (() => void) | undefined;
    let cancelled = false;
    onSplitProgress((ev) => {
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
        setPlanned([]);
        setPlanError(null);
        lastClickedPageRef.current = null;
        setLoadState({ status: "loading", path });
      }

      try {
        const info = await pdfViewOpen(path, password);
        closeActiveDoc();
        docIdRef.current = info.id;
        passwordRef.current = password;
        const { dir } = splitPath(path);
        setOutDir(dir);
        setRangesText(info.pages.length > 1 ? `1-${Math.ceil(info.pages.length / 2)}, ${Math.ceil(info.pages.length / 2) + 1}-${info.pages.length}` : "1");
        setEveryCount(String(Math.min(2, Math.max(1, info.pages.length))));
        setLoadState({ status: "ready", info, locked: password !== null });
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

  useIncomingFiles(SPLIT_TOOL_ID, (files) => {
    if (files[0]) void openFile(files[0]);
  });

  useUnsavedWork((loadState.status !== "empty" && !result) || running);

  usePdfFileDrop((path) => void openFile(path), setIsDragging, running);

  const buildModeInput = useCallback((): SplitModeInput | null => {
    if (mode === "ranges") return { mode: "ranges", ranges: rangesText };
    if (mode === "extract") return { mode: "extract", ranges: rangesText };
    if (mode === "eachPage") return { mode: "eachPage" };
    const trimmed = everyCount.trim();
    if (!/^\d+$/.test(trimmed)) return null;
    const count = Number.parseInt(trimmed, 10);
    return { mode: "every", count };
  }, [everyCount, mode, rangesText]);

  // Live preview powered by Rust `plan_split`.
  const activeInfo = loadState.status === "ready" ? loadState.info : null;
  useEffect(() => {
    if (!activeInfo) {
      setPlanned([]);
      setPlanError(null);
      return;
    }

    const modeInput = buildModeInput();
    if (!modeInput) {
      setPlanned([]);
      setPlanError("Digite um número inteiro maior ou igual a 1.");
      setPlanning(false);
      return;
    }

    let cancelled = false;
    setPlanning(true);
    const timer = window.setTimeout(() => {
      void planSplitPdf({
        stem: pdfStem(activeInfo.path),
        pages: activeInfo.pages.length,
        ...modeInput,
      })
        .then((parts) => {
          if (cancelled) return;
          setPlanned(parts);
          setPlanError(null);
        })
        .catch((err) => {
          if (cancelled) return;
          const parsed = parsePdfToolError(err);
          setPlanned([]);
          setPlanError(formatRangeError(parsed));
        })
        .finally(() => {
          if (!cancelled) setPlanning(false);
        });
    }, 90);

    return () => {
      cancelled = true;
      window.clearTimeout(timer);
    };
  }, [activeInfo, buildModeInput]);

  const { selected: selectedPages, badges: pageBadges } = useMemo(
    () => buildThumbnailHighlights(planned, mode),
    [mode, planned],
  );

  const handleThumbnailClick = useCallback(
    (page: number, event: MouseEvent<HTMLButtonElement>) => {
      if (!activeInfo || running) return;
      playSound("click");
      const total = activeInfo.pages.length;

      // In every / eachPage mode, clicking a thumbnail switches to Extract so the user
      // can visually pick pages without fighting the mode selector.
      if (mode === "every" || mode === "eachPage") {
        setMode("extract");
        setRangesText(String(page));
        lastClickedPageRef.current = page;
        return;
      }

      if (event.shiftKey && lastClickedPageRef.current !== null) {
        const anchor = lastClickedPageRef.current;
        setRangesText((prev) => addSpanToRangeText(prev, anchor, page, total));
      } else {
        setRangesText((prev) => togglePageInRangeText(prev, page, total));
      }
      lastClickedPageRef.current = page;
    },
    [activeInfo, mode, playSound, running],
  );

  const handlePickOutDir = async () => {
    if (running) return;
    playSound("click");
    try {
      const picked = await pickOutputFolder(outDir || null, "Onde salvar os PDFs divididos?");
      if (picked) setOutDir(picked);
    } catch (err) {
      say({
        tone: "error",
        text: "Não consegui abrir a janela de pastas.",
        detail: err instanceof Error ? err.message : String(err),
      });
    }
  };

  const resetTool = () => {
    closeActiveDoc();
    wipeSecret();
    setResult(null);
    setShouldFocusResult(false);
    setPlanned([]);
    setPlanError(null);
    setLoadState({ status: "empty" });
    setFocusDropSeq((n) => n + 1);
  };

  const handleSplit = async (startedFromButton: boolean) => {
    if (!activeInfo || runningRef.current || planError || planned.length === 0 || !outDir) return;
    const modeInput = buildModeInput();
    if (!modeInput) return;

    runningRef.current = true;
    startedFromButtonRef.current = startedFromButton;
    setRunning(true);
    setCancelling(false);
    setProgress(null);

    try {
      const report = await splitPdf({
        input: activeInfo.path,
        password: passwordRef.current,
        outDir,
        replace: replaceExisting,
        ...modeInput,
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
        text: "Não consegui cancelar a divisão.",
        detail: err instanceof Error ? err.message : String(err),
      });
    }
  };

  const protectReady = findTool("protect-pdf")?.status === "ready";

  const renderSuccess = () => {
    if (!result) return null;
    const first = result.parts[0];
    const folder = first ? splitPath(first.output).folder : outDir;
    const count = result.parts.length;

    const facts: SuccessCardFact[] = [
      { value: mergeCopy.fileCount(count) },
      { value: mergeCopy.pageCount(result.totalPages) },
      { value: formatBytes(result.totalBytes) },
    ];
    if (folder) {
      facts.push({ label: "Pasta", value: folder, title: outDir });
    }

    const secondaryActions: SuccessCardAction[] = [];
    if (first) {
      secondaryActions.push({
        label: "Mostrar na pasta",
        icon: FolderOpen,
        onClick: () => {
          playSound("click");
          void revealFile(first.output).catch((err) =>
            say({
              tone: "error",
              text: "Não consegui abrir a pasta do arquivo.",
              detail: err instanceof Error ? err.message : String(err),
            }),
          );
        },
      });
      secondaryActions.push({
        label: "Perguntar ao Folio",
        icon: MessageCircle,
        onClick: () => {
          askFolioWithFile(first.output);
        },
      });
    }
    if (count === 1 && first && protectReady) {
      secondaryActions.push({
        label: "Proteger com senha",
        icon: Lock,
        onClick: () => {
          playSound("click");
          openTool("protect-pdf", [first.output]);
        },
      });
    } else if (count > 1) {
      secondaryActions.push({
        label: "Mesclar PDFs",
        icon: Layers,
        onClick: () => {
          playSound("click");
          openTool(
            "merge-pdf",
            result.parts.map((p) => p.output),
          );
        },
      });
    }
    secondaryActions.push({
      label: "Dividir outro",
      icon: Scissors,
      onClick: () => {
        playSound("click");
        resetTool();
      },
    });

    const title =
      count === 1
        ? "Pronto! 1 PDF separado"
        : `Pronto! ${formatCount(count)} PDFs criados`;

    return (
      <SuccessCard
        tone="success"
        title={title}
        description={
          count === 1 && first
            ? splitPath(first.output).fileName
            : `Salvos na pasta ${folder || outDir}`
        }
        facts={facts}
        primaryAction={
          first
            ? {
                label: count === 1 ? "Ver PDF" : "Ver primeiro PDF",
                icon: FileText,
                onClick: () => {
                  playSound("click");
                  openDocument({ kind: "pdf", path: first.output });
                },
              }
            : undefined
        }
        secondaryActions={secondaryActions}
        autoFocus={shouldFocusResult}
      />
    );
  };

  const progressPercent =
    progress && progress.total > 0 ? Math.round((progress.done / progress.total) * 100) : 0;

  const canSplit =
    Boolean(activeInfo) &&
    !running &&
    !planning &&
    !planError &&
    planned.length > 0 &&
    outDir.trim().length > 0;

  return (
    <PdfToolShell
      icon={Scissors}
      title="Dividir PDF"
      description="Separe páginas em novos arquivos por intervalos, blocos ou uma por página — sem mexer no original."
      layout={result || loadState.status !== "ready" ? "stack" : "split-preview"}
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
      preview={
        !result && loadState.status === "ready" ? (
          <div className="flex flex-col gap-3">
            <div className="flex flex-wrap items-center justify-between gap-2">
              <h2 className="text-sm font-semibold">Miniaturas das páginas</h2>
              <span className="text-xs text-muted-foreground">
                {mode === "ranges" || mode === "extract"
                  ? "Clique para marcar · Shift+clique seleciona intervalo"
                  : "Clique em uma página para extrair"}
              </span>
            </div>
            <PdfThumbnailGrid
              docId={loadState.info.id}
              pages={loadState.info.pages}
              selectedPages={selectedPages}
              pageBadges={pageBadges}
              onPageClick={handleThumbnailClick}
              maxHeightClass="max-h-[600px]"
            />
          </div>
        ) : null
      }
    >
      {result ? (
        renderSuccess()
      ) : loadState.status === "empty" ? (
        <PdfDropZone
          isDragging={isDragging}
          onPickFile={(path) => void openFile(path)}
          title="Arraste o PDF que você quer dividir"
          subtitle="Você escolhe os intervalos ou clica direto nas miniaturas e vê os nomes dos arquivos antes de salvar."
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
            description="Esse PDF pede senha. As partes divididas continuam protegidas com essa mesma senha."
            submitLabel="Desbloquear para dividir"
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
          {/* Mode selector */}
          <section className="flex flex-col gap-3 rounded-2xl border bg-card p-5 shadow-xs">
            <h2 className="text-sm font-semibold">Como você quer dividir?</h2>
            <div
              role="radiogroup"
              aria-label="Modo de divisão"
              className="grid grid-cols-1 gap-2 sm:grid-cols-2"
            >
              {MODE_OPTIONS.map((opt) => {
                const active = mode === opt.id;
                return (
                  <button
                    key={opt.id}
                    type="button"
                    role="radio"
                    aria-checked={active}
                    disabled={running}
                    data-testid={`split-mode-${opt.id}`}
                    onClick={() => {
                      playSound("click");
                      setMode(opt.id);
                    }}
                    className={cn(
                      "flex flex-col gap-0.5 rounded-xl border px-3 py-2.5 text-left transition-colors outline-none focus-visible:ring-3 focus-visible:ring-ring/50",
                      active
                        ? "border-primary bg-primary/[0.08] text-foreground"
                        : "border-border bg-background/60 text-foreground/85 hover:border-foreground/20",
                    )}
                  >
                    <span className="text-sm font-medium">{opt.label}</span>
                    <span className="text-xs text-muted-foreground">{opt.hint}</span>
                  </button>
                );
              })}
            </div>

            {mode === "ranges" || mode === "extract" ? (
              <div className="mt-1 flex flex-col gap-1.5">
                <Label htmlFor="split-ranges-input">
                  {mode === "ranges" ? "Intervalos de páginas" : "Páginas para extrair"}
                </Label>
                <Input
                  id="split-ranges-input"
                  data-testid="split-ranges-input"
                  value={rangesText}
                  disabled={running}
                  placeholder="Ex.: 1-3, 5, 8-"
                  aria-invalid={planError ? true : undefined}
                  aria-describedby={planError ? "split-range-error" : "split-range-help"}
                  onChange={(e) => setRangesText(e.currentTarget.value)}
                />
                {planError ? (
                  <p
                    id="split-range-error"
                    role="alert"
                    data-testid="split-range-error"
                    className="text-xs font-medium text-destructive"
                  >
                    {planError}
                  </p>
                ) : (
                  <p id="split-range-help" className="text-xs text-muted-foreground">
                    Separe por vírgula. Use <code className="font-mono">8-</code> para ir até o
                    final ({formatCount(loadState.info.pages.length)} páginas no total).
                  </p>
                )}
              </div>
            ) : mode === "every" ? (
              <div className="mt-1 flex flex-col gap-1.5">
                <Label htmlFor="split-every-input">Quantas páginas em cada arquivo?</Label>
                <Input
                  id="split-every-input"
                  data-testid="split-every-input"
                  type="number"
                  min={1}
                  max={loadState.info.pages.length}
                  value={everyCount}
                  disabled={running}
                  aria-invalid={planError ? true : undefined}
                  onChange={(e) => setEveryCount(e.currentTarget.value)}
                  className="max-w-36 tabular-nums"
                />
                {planError ? (
                  <p role="alert" data-testid="split-range-error" className="text-xs font-medium text-destructive">
                    {planError}
                  </p>
                ) : null}
              </div>
            ) : planError ? (
              <p role="alert" data-testid="split-range-error" className="text-xs font-medium text-destructive">
                {planError}
              </p>
            ) : null}
          </section>

          {/* Live output preview */}
          <section
            aria-label="Prévia dos arquivos"
            data-testid="split-preview-list"
            className="flex flex-col gap-2.5 rounded-2xl border bg-card p-5 shadow-xs"
          >
            <div className="flex items-center justify-between gap-2">
              <h2 className="text-sm font-semibold">Arquivos que serão criados</h2>
              <Badge variant="secondary" className="tabular-nums">
                {planning ? "Calculando…" : mergeCopy.fileCount(planned.length)}
              </Badge>
            </div>
            {planned.length > 0 ? (
              <ul className="flex max-h-56 flex-col gap-1.5 overflow-y-auto pr-1">
                {planned.slice(0, PREVIEW_LIST_CAP).map((part, idx) => (
                  <li
                    key={`${idx}-${part.name}`}
                    className="flex items-center justify-between gap-2 rounded-lg border border-border/60 bg-muted/30 px-3 py-1.5 text-xs"
                  >
                    <span className="min-w-0 flex-1 truncate font-medium" title={part.name}>
                      {part.name}
                    </span>
                    <span className="shrink-0 text-muted-foreground tabular-nums">
                      {mergeCopy.pageCount(part.pageCount)}
                    </span>
                  </li>
                ))}
                {planned.length > PREVIEW_LIST_CAP ? (
                  <li className="px-2 py-1 text-center text-xs text-muted-foreground">
                    … e mais {formatCount(planned.length - PREVIEW_LIST_CAP)} arquivos
                  </li>
                ) : null}
              </ul>
            ) : (
              <p className="text-xs text-muted-foreground">
                {planError
                  ? "Corrija os intervalos acima para ver os arquivos."
                  : "Escolha um modo ou clique nas páginas ao lado."}
              </p>
            )}
          </section>

          {/* Destination & submit */}
          <section className="flex flex-col gap-4 rounded-2xl border bg-card p-5 shadow-xs">
            <div className="flex flex-col gap-2">
              <Label>Pasta de destino</Label>
              <div className="flex items-center gap-2">
                <div
                  className="min-w-0 flex-1 truncate rounded-lg border bg-muted/35 px-3 py-2 font-mono text-xs text-muted-foreground"
                  title={outDir}
                >
                  {outDir || "Nenhuma pasta escolhida"}
                </div>
                <Button
                  type="button"
                  variant="outline"
                  size="sm"
                  disabled={running}
                  onClick={() => void handlePickOutDir()}
                >
                  <FolderOpen size={15} />
                  Trocar pasta
                </Button>
              </div>
            </div>

            <div className="flex items-center justify-between gap-3">
              <Label htmlFor="split-replace-switch" className="text-xs font-normal text-muted-foreground">
                Substituir arquivos com o mesmo nome se já existirem
              </Label>
              <Switch
                id="split-replace-switch"
                checked={replaceExisting}
                disabled={running}
                onCheckedChange={setReplaceExisting}
              />
            </div>

            {running ? (
              <div className="flex flex-col gap-2.5 pt-1">
                <div className="flex items-center justify-between text-xs text-muted-foreground tabular-nums">
                  <span>
                    {progress?.phase === "finalizing"
                      ? "Finalizando os arquivos…"
                      : progress
                        ? `Criando arquivos… ${formatCount(progress.done)} de ${formatCount(progress.total)}`
                        : "Preparando divisão…"}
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
              <div className="flex items-center justify-end pt-1">
                <AnimateIcon animateOnHover asChild>
                  <Button
                    type="button"
                    size="lg"
                    disabled={!canSplit}
                    data-testid="split-submit-button"
                    onBlur={() => {
                      startedFromButtonRef.current = false;
                    }}
                    onClick={() => void handleSplit(true)}
                  >
                    <Scissors />
                    Dividir PDF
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
