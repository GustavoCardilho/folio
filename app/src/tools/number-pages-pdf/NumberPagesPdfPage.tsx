import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { AnimateIcon } from "@animate-ui/react/icons";
import { CircleAlert, FileText } from "lucide-react";

import {
  cancelPdfTool,
  numberPagesPdf,
  onEditProgress,
  pdfInfo,
  pdfViewClose,
  pdfViewOpen,
  pickSavePdfPath,
  revealFile,
} from "@/api";
import { useIncomingFiles, useNavigation, useWorkInProgress } from "@/app/navigation";
import { FolderOpen } from "@/components/animate-ui/icons/folder-open";
import { Hash } from "@/components/animate-ui/icons/hash";
import { Stamp } from "@/components/animate-ui/icons/stamp";
import { SuccessCard, type SuccessCardAction, type SuccessCardFact } from "@/components/SuccessCard";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import { Progress } from "@/components/ui/progress";
import { Slider } from "@/components/ui/slider";
import { Switch } from "@/components/ui/switch";
import { useFolio } from "@/folio/folio";
import { cn } from "@/lib/utils";
import { usePanel } from "@/panel/panel";
import { usePreferences } from "@/settings/preferences";
import { copy as mergeCopy, formatBytes, formatCount } from "@/tools/merge-pdf/copy";
import { resolveSavePdfPath, splitPath } from "@/tools/merge-pdf/list";
import {
  formatPdfToolError,
  formatRangeError,
  parsePdfToolError,
  signedInputWarning,
  suggestToolOutputPath,
} from "@/tools/pdf-tool/errors";
import { PasswordPrompt } from "@/tools/pdf-tool/PasswordPrompt";
import { PdfDropZone, PdfFileBar, usePdfFileDrop } from "@/tools/pdf-tool/PdfFilePicker";
import { PdfToolShell } from "@/tools/pdf-tool/PdfToolShell";
import { SignedWarning } from "@/tools/pdf-tool/SignedWarning";
import { StampPreview } from "@/tools/pdf-tool/StampPreview";
import type {
  EditProgress,
  EditReport,
  NumberingInput,
  NumberPosition,
  PdfToolError,
  PdfViewInfo,
  StampInput,
} from "@/tools/pdf-tool/types";

export const NUMBER_PAGES_TOOL_ID = "number-pages-pdf";

const NUMBER_TEMPLATES = [
  "{n}",
  "{n} de {total}",
  "Página {n}",
  "Página {n} de {total}",
] as const;

const COLOR_SWATCHES = [
  { hex: "#4a4640", label: "Grafite suave" },
  { hex: "#000000", label: "Preto" },
  { hex: "#666666", label: "Cinza" },
  { hex: "#d74a21", label: "Coral" },
  { hex: "#1d4ed8", label: "Azul" },
] as const;

const TOP_POSITIONS: { id: NumberPosition; label: string; align: string }[] = [
  { id: "topLeft", label: "Topo esquerdo", align: "justify-start" },
  { id: "topCenter", label: "Topo centro", align: "justify-center" },
  { id: "topRight", label: "Topo direito", align: "justify-end" },
];

const BOTTOM_POSITIONS: { id: NumberPosition; label: string; align: string }[] = [
  { id: "bottomLeft", label: "Rodapé esquerdo", align: "justify-start" },
  { id: "bottomCenter", label: "Rodapé centro", align: "justify-center" },
  { id: "bottomRight", label: "Rodapé direito", align: "justify-end" },
];

/** Render a live Portuguese example of `template` for the first numbered page. */
export function formatNumberExample(
  template: string,
  startNumber: number,
  totalPages: number,
  skipCover: boolean,
): string {
  const numbered = skipCover && totalPages > 1 ? totalPages - 1 : Math.max(1, totalPages);
  const total = startNumber + numbered - 1;
  return template.replaceAll("{n}", String(startNumber)).replaceAll("{total}", String(total));
}

type LoadState =
  | { status: "empty" }
  | { status: "loading"; path: string }
  | { status: "locked"; path: string; error: string | null; submitting: boolean }
  | { status: "error"; path: string; error: PdfToolError }
  | { status: "ready"; info: PdfViewInfo; locked: boolean; signed: boolean };

/** Números de página: 6-position visual picker, live format examples, skip cover & live preview. */
export function NumberPagesPdfPage() {
  const { say, playSound } = useFolio();
  const { openDocument } = usePanel();
  const { openTool } = useNavigation();
  const { preferences, setToolOption } = usePreferences();

  const opts = preferences.toolOptions.numberPages;

  const [loadState, setLoadState] = useState<LoadState>({ status: "empty" });
  const [isDragging, setIsDragging] = useState(false);
  const [focusDropSeq, setFocusDropSeq] = useState(0);

  const [customRanges, setCustomRanges] = useState("");
  const [useCustomRanges, setUseCustomRanges] = useState(false);
  const [previewPage, setPreviewPage] = useState(1);
  const [previewError, setPreviewError] = useState<PdfToolError | null>(null);

  const [running, setRunning] = useState(false);
  const [cancelling, setCancelling] = useState(false);
  const [progress, setProgress] = useState<EditProgress | null>(null);
  const [result, setResult] = useState<EditReport | null>(null);
  const [shouldFocusResult, setShouldFocusResult] = useState(false);

  const docIdRef = useRef<string | null>(null);
  const passwordRef = useRef<string | null>(null);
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
        setPreviewError(null);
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
        setPreviewPage(opts.skipCover && viewInfo.pages.length > 1 ? 2 : 1);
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
    [closeActiveDoc, opts.skipCover, wipeSecret],
  );

  useIncomingFiles(NUMBER_PAGES_TOOL_ID, (files) => {
    if (files[0]) void openFile(files[0]);
  });

  useWorkInProgress((loadState.status !== "empty" && !result) || running);

  usePdfFileDrop((path) => void openFile(path), setIsDragging, running);

  const resetTool = () => {
    closeActiveDoc();
    wipeSecret();
    setResult(null);
    setShouldFocusResult(false);
    setPreviewError(null);
    setLoadState({ status: "empty" });
    setFocusDropSeq((n) => n + 1);
  };

  const activeInfo = loadState.status === "ready" ? loadState.info : null;
  const totalPages = activeInfo?.pages.length ?? 8;

  const effectivePages = useMemo<string | null>(() => {
    if (useCustomRanges) {
      return customRanges.trim() ? customRanges.trim() : null;
    }
    if (opts.skipCover && totalPages > 1) return "2-";
    return null;
  }, [customRanges, opts.skipCover, totalPages, useCustomRanges]);

  const numberingInput = useMemo<NumberingInput | null>(() => {
    if (!opts.template.trim()) return null;
    return {
      position: opts.position,
      template: opts.template,
      startNumber: opts.startNumber,
      pages: effectivePages,
      size: opts.size,
      margin: opts.margin,
      color: opts.color,
    };
  }, [effectivePages, opts]);

  const previewStamp = useMemo<StampInput | null>(
    () => (numberingInput ? { kind: "numbering", ...numberingInput } : null),
    [numberingInput],
  );

  const isRangeError = Boolean(
    previewError &&
      (previewError.code === "range_empty" ||
        previewError.code === "range_invalid_part" ||
        previewError.code === "range_out_of_bounds" ||
        previewError.code === "range_reversed"),
  );

  const canSave = Boolean(activeInfo && numberingInput && !running && !previewError);

  const handleSave = async () => {
    if (!activeInfo || !numberingInput || runningRef.current || previewError) return;

    startedFromButtonRef.current = true;
    const suggested = suggestToolOutputPath(activeInfo.path, "numerado");
    let output: string | null;
    try {
      output = await resolveSavePdfPath(suggested, (defaultPath) =>
        pickSavePdfPath(defaultPath, "Salvar PDF numerado"),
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
      const report = await numberPagesPdf({
        input: activeInfo.path,
        password: passwordRef.current,
        numbering: numberingInput,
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
      if (parsed.code === "unsupported_text") {
        setPreviewError(parsed);
      } else {
        const msg = formatPdfToolError(parsed);
        say({ tone: msg.tone, text: msg.text, detail: msg.detail });
      }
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
        label: "Marca d'água",
        icon: Stamp,
        onClick: () => {
          playSound("click");
          openTool("watermark-pdf", [result.output]);
        },
      },
      {
        label: "Numerar outro",
        icon: Hash,
        onClick: () => {
          playSound("click");
          resetTool();
        },
      },
    ];

    return (
      <SuccessCard
        tone="success"
        title="Pronto! Páginas numeradas"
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
      icon={Hash}
      title="Números de página"
      description="Adicione numeração limpa no topo ou rodapé das páginas, com prévia real para ver se não cai em cima do texto."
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
          <div className="flex flex-col gap-2">
            {opts.skipCover && !useCustomRanges && previewPage === 1 && totalPages > 1 ? (
              <div className="flex items-center justify-between gap-2 rounded-xl border bg-muted/45 px-3.5 py-2 text-xs text-muted-foreground">
                <span>A capa (página 1) fica sem número.</span>
                <Button
                  type="button"
                  size="xs"
                  variant="outline"
                  onClick={() => setPreviewPage(2)}
                >
                  Ver página 2
                </Button>
              </div>
            ) : null}
            <StampPreview
              docId={loadState.info.id}
              pages={loadState.info.pages}
              page={previewPage}
              onPageChange={setPreviewPage}
              stamp={previewStamp}
              emptyHint="Digite um formato ao lado para ver os números na página."
              onErrorChange={setPreviewError}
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
          title="Arraste o PDF que você quer numerar"
          subtitle="Escolha a posição, o formato e confira na prévia real antes de salvar a cópia numerada."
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
            description="Esse PDF pede senha. O arquivo numerado continua protegido com essa mesma senha."
            submitLabel="Desbloquear para numerar"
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

          {/* Six positions on a miniature page */}
          <section className="flex flex-col gap-3 rounded-2xl border bg-card p-5 shadow-xs">
            <Label>Onde colocar o número?</Label>
            <div
              role="radiogroup"
              aria-label="Posição dos números na página"
              data-testid="number-position-picker"
              className="mx-auto flex h-44 w-full max-w-[220px] flex-col justify-between rounded-xl border bg-background p-2.5 shadow-xs"
            >
              <div className="grid grid-cols-3 gap-1.5">
                {TOP_POSITIONS.map((pos) => {
                  const active = opts.position === pos.id;
                  return (
                    <button
                      key={pos.id}
                      type="button"
                      role="radio"
                      aria-checked={active}
                      aria-label={pos.label}
                      title={pos.label}
                      disabled={running}
                      data-testid={`num-pos-${pos.id}`}
                      onClick={() => {
                        playSound("click");
                        setToolOption("numberPages", { position: pos.id });
                      }}
                      className={cn(
                        "flex h-7 items-center rounded-md border px-1.5 text-[10px] font-semibold tabular-nums transition-colors outline-none focus-visible:ring-2 focus-visible:ring-ring",
                        pos.align,
                        active
                          ? "border-primary bg-primary text-primary-foreground"
                          : "border-border/80 bg-muted/40 text-muted-foreground hover:border-foreground/30",
                      )}
                    >
                      1
                    </button>
                  );
                })}
              </div>

              {/* Miniature page content lines */}
              <div aria-hidden="true" className="flex flex-col gap-1.5 px-3 py-2 opacity-40">
                <span className="h-1.5 w-3/4 rounded-full bg-muted-foreground/40" />
                <span className="h-1.5 w-full rounded-full bg-muted-foreground/30" />
                <span className="h-1.5 w-5/6 rounded-full bg-muted-foreground/30" />
                <span className="h-1.5 w-2/3 rounded-full bg-muted-foreground/30" />
              </div>

              <div className="grid grid-cols-3 gap-1.5">
                {BOTTOM_POSITIONS.map((pos) => {
                  const active = opts.position === pos.id;
                  return (
                    <button
                      key={pos.id}
                      type="button"
                      role="radio"
                      aria-checked={active}
                      aria-label={pos.label}
                      title={pos.label}
                      disabled={running}
                      data-testid={`num-pos-${pos.id}`}
                      onClick={() => {
                        playSound("click");
                        setToolOption("numberPages", { position: pos.id });
                      }}
                      className={cn(
                        "flex h-7 items-center rounded-md border px-1.5 text-[10px] font-semibold tabular-nums transition-colors outline-none focus-visible:ring-2 focus-visible:ring-ring",
                        pos.align,
                        active
                          ? "border-primary bg-primary text-primary-foreground"
                          : "border-border/80 bg-muted/40 text-muted-foreground hover:border-foreground/30",
                      )}
                    >
                      1
                    </button>
                  );
                })}
              </div>
            </div>
          </section>

          {/* Format templates with live examples & start number */}
          <section className="flex flex-col gap-4 rounded-2xl border bg-card p-5 shadow-xs">
            <div className="flex flex-col gap-2">
              <Label>Formato</Label>
              <div className="grid grid-cols-2 gap-2">
                {NUMBER_TEMPLATES.map((tpl) => {
                  const active = opts.template === tpl;
                  const example = formatNumberExample(
                    tpl,
                    opts.startNumber,
                    totalPages,
                    opts.skipCover && !useCustomRanges,
                  );
                  return (
                    <button
                      key={tpl}
                      type="button"
                      disabled={running}
                      data-testid={`num-tpl-${tpl}`}
                      onClick={() => {
                        playSound("click");
                        setToolOption("numberPages", { template: tpl });
                      }}
                      className={cn(
                        "flex flex-col gap-0.5 rounded-xl border px-3 py-2 text-left transition-colors outline-none focus-visible:ring-2 focus-visible:ring-ring",
                        active
                          ? "border-primary bg-primary/[0.08]"
                          : "border-border bg-background/60 hover:border-foreground/20",
                      )}
                    >
                      <span className="text-sm font-semibold tabular-nums">{example}</span>
                      <span className="font-mono text-[11px] text-muted-foreground">{tpl}</span>
                    </button>
                  );
                })}
              </div>

              <div className="mt-1 flex flex-col gap-1">
                <Label htmlFor="number-template-input" className="text-xs text-muted-foreground">
                  Personalizar texto (use <code className="font-mono">{"{n}"}</code> e{" "}
                  <code className="font-mono">{"{total}"}</code>)
                </Label>
                <Input
                  id="number-template-input"
                  data-testid="number-template-input"
                  value={opts.template}
                  disabled={running}
                  onChange={(e) => setToolOption("numberPages", { template: e.currentTarget.value })}
                />
              </div>

              {previewError?.code === "unsupported_text" ? (
                <p
                  role="alert"
                  data-testid="number-unsupported-text"
                  className="text-xs font-medium text-destructive"
                >
                  {previewError.detail
                    ? `Esses caracteres não existem na fonte dos números: “${previewError.detail}”. Use apenas letras latinas e números.`
                    : "Esse formato contém caracteres que a fonte não suporta."}
                </p>
              ) : null}
            </div>

            <div className="grid grid-cols-1 gap-4 sm:grid-cols-2">
              <div className="flex flex-col gap-1.5">
                <Label htmlFor="number-start-input">Começar em</Label>
                <Input
                  id="number-start-input"
                  data-testid="number-start-input"
                  type="number"
                  min={0}
                  max={99999}
                  value={opts.startNumber}
                  disabled={running}
                  className="tabular-nums"
                  onChange={(e) => {
                    const parsed = Number.parseInt(e.currentTarget.value, 10);
                    setToolOption("numberPages", {
                      startNumber: Number.isFinite(parsed) && parsed >= 0 ? parsed : 1,
                    });
                  }}
                />
              </div>

              <div className="flex items-center justify-between gap-3 rounded-xl border bg-muted/30 px-3 py-2">
                <div className="flex flex-col">
                  <Label htmlFor="number-skip-cover" className="text-xs font-medium">
                    Pular a capa
                  </Label>
                  <span className="text-[11px] text-muted-foreground">Começa na página 2</span>
                </div>
                <Switch
                  id="number-skip-cover"
                  data-testid="number-skip-cover"
                  checked={opts.skipCover && !useCustomRanges}
                  disabled={running || totalPages <= 1}
                  onCheckedChange={(checked) => {
                    setUseCustomRanges(false);
                    setToolOption("numberPages", { skipCover: checked });
                    if (checked && totalPages > 1 && previewPage === 1) setPreviewPage(2);
                  }}
                />
              </div>
            </div>

            <div className="flex flex-col gap-1.5">
              <div className="flex items-center justify-between">
                <Label className="text-xs text-muted-foreground">Intervalo personalizado</Label>
                <button
                  type="button"
                  disabled={running}
                  onClick={() => setUseCustomRanges((v) => !v)}
                  className="text-xs font-medium text-primary hover:underline"
                >
                  {useCustomRanges ? "Voltar ao padrão" : "Escolher páginas específicas"}
                </button>
              </div>
              {useCustomRanges ? (
                <>
                  <Input
                    value={customRanges}
                    disabled={running}
                    placeholder="Ex.: 2-10"
                    aria-invalid={isRangeError ? true : undefined}
                    onChange={(e) => setCustomRanges(e.currentTarget.value)}
                  />
                  {isRangeError && previewError ? (
                    <p role="alert" className="text-xs font-medium text-destructive">
                      {formatRangeError(previewError)}
                    </p>
                  ) : null}
                </>
              ) : null}
            </div>
          </section>

          {/* Size, Margin, Color */}
          <section className="flex flex-col gap-4 rounded-2xl border bg-card p-5 shadow-xs">
            <div className="flex flex-col gap-2">
              <div className="flex items-center justify-between text-xs">
                <Label>Tamanho da fonte</Label>
                <span className="font-medium text-muted-foreground tabular-nums">
                  {Math.round(opts.size)} pt
                </span>
              </div>
              <Slider
                min={6}
                max={36}
                step={1}
                disabled={running}
                value={[Math.round(opts.size)]}
                onValueChange={([v]) => setToolOption("numberPages", { size: v })}
              />
            </div>

            <div className="flex flex-col gap-2">
              <div className="flex items-center justify-between text-xs">
                <Label>Margem da borda</Label>
                <span className="font-medium text-muted-foreground tabular-nums">
                  {Math.round(opts.margin)} pt
                </span>
              </div>
              <Slider
                min={8}
                max={96}
                step={2}
                disabled={running}
                value={[Math.round(opts.margin)]}
                onValueChange={([v]) => setToolOption("numberPages", { margin: v })}
              />
            </div>

            <div className="flex flex-col gap-1.5">
              <Label>Cor</Label>
              <div className="flex flex-wrap items-center gap-2">
                {COLOR_SWATCHES.map((swatch) => (
                  <button
                    key={swatch.hex}
                    type="button"
                    aria-label={swatch.label}
                    title={swatch.label}
                    disabled={running}
                    onClick={() => setToolOption("numberPages", { color: swatch.hex })}
                    className={cn(
                      "size-6 rounded-full border border-black/15 transition-transform outline-none focus-visible:ring-2 focus-visible:ring-ring",
                      opts.color.toLowerCase() === swatch.hex && "scale-110 ring-2 ring-primary ring-offset-2 ring-offset-background",
                    )}
                    style={{ backgroundColor: swatch.hex }}
                  />
                ))}
                <label className="inline-flex items-center gap-1.5 rounded-lg border px-2 py-1 text-xs text-muted-foreground">
                  <input
                    type="color"
                    aria-label="Escolher outra cor"
                    value={opts.color}
                    disabled={running}
                    onChange={(e) => setToolOption("numberPages", { color: e.currentTarget.value })}
                    className="size-4 cursor-pointer border-0 bg-transparent p-0"
                  />
                  <span className="font-mono uppercase">{opts.color}</span>
                </label>
              </div>
            </div>
          </section>

          {/* Save / progress */}
          <section className="flex flex-col gap-3 rounded-2xl border bg-card p-5 shadow-xs">
            {running ? (
              <div className="flex flex-col gap-2.5">
                <div className="flex items-center justify-between text-xs text-muted-foreground tabular-nums">
                  <span>
                    {progress?.phase === "saving"
                      ? "Salvando o PDF numerado…"
                      : progress
                        ? `Numerando páginas… ${formatCount(progress.done)} de ${formatCount(progress.total)}`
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
              <div className="flex items-center justify-between gap-3">
                <span className="text-xs text-muted-foreground">
                  Vou pedir onde salvar o PDF numerado.
                </span>
                <AnimateIcon animateOnHover asChild>
                  <Button
                    type="button"
                    size="lg"
                    disabled={!canSave}
                    data-testid="number-submit-button"
                    onBlur={() => {
                      startedFromButtonRef.current = false;
                    }}
                    onClick={() => void handleSave()}
                  >
                    <Hash />
                    Numerar páginas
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
