import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { AnimateIcon } from "@animate-ui/react/icons";
import { CircleAlert, FileText, Grid3X3, Image as ImageIcon, Layers, Type } from "lucide-react";

import {
  cancelPdfTool,
  onEditProgress,
  pdfInfo,
  pdfViewClose,
  pdfViewOpen,
  pickSavePdfPath,
  pickWatermarkImage,
  revealFile,
  watermarkPdf,
} from "@/api";
import { useIncomingFiles, useNavigation, useWorkInProgress } from "@/app/navigation";
import { FolderOpen } from "@/components/animate-ui/icons/folder-open";
import { Lock } from "@/components/animate-ui/icons/lock";
import { Stamp } from "@/components/animate-ui/icons/stamp";
import { SuccessCard, type SuccessCardAction, type SuccessCardFact } from "@/components/SuccessCard";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import { Progress } from "@/components/ui/progress";
import { Slider } from "@/components/ui/slider";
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
  PdfToolError,
  PdfViewInfo,
  StampInput,
  WatermarkInput,
  WatermarkPosition,
} from "@/tools/pdf-tool/types";

export const WATERMARK_TOOL_ID = "watermark-pdf";

const TEXT_PRESETS = ["CONFIDENCIAL", "RASCUNHO", "CÓPIA"] as const;

const COLOR_SWATCHES = [
  { hex: "#666666", label: "Cinza" },
  { hex: "#2f2b25", label: "Grafite" },
  { hex: "#d74a21", label: "Coral" },
  { hex: "#b91c1c", label: "Vermelho" },
  { hex: "#1d4ed8", label: "Azul" },
  { hex: "#15803d", label: "Verde" },
] as const;

const POSITION_GRID: { id: WatermarkPosition; label: string }[] = [
  { id: "topLeft", label: "Topo esquerdo" },
  { id: "topCenter", label: "Topo centro" },
  { id: "topRight", label: "Topo direito" },
  { id: "middleLeft", label: "Meio esquerdo" },
  { id: "center", label: "Centro" },
  { id: "middleRight", label: "Meio direito" },
  { id: "bottomLeft", label: "Rodapé esquerdo" },
  { id: "bottomCenter", label: "Rodapé centro" },
  { id: "bottomRight", label: "Rodapé direito" },
];

type LoadState =
  | { status: "empty" }
  | { status: "loading"; path: string }
  | { status: "locked"; path: string; error: string | null; submitting: boolean }
  | { status: "error"; path: string; error: PdfToolError }
  | { status: "ready"; info: PdfViewInfo; locked: boolean; signed: boolean };

/** Marca d'água: text or image, presets, 3×3 + tiled picker, layer, ranges and live engine preview. */
export function WatermarkPdfPage() {
  const { say, playSound } = useFolio();
  const { openDocument } = usePanel();
  const { openTool } = useNavigation();
  const { preferences, setToolOption } = usePreferences();

  const opts = preferences.toolOptions.watermark;

  const [loadState, setLoadState] = useState<LoadState>({ status: "empty" });
  const [isDragging, setIsDragging] = useState(false);
  const [focusDropSeq, setFocusDropSeq] = useState(0);

  // Ephemeral (never persisted to preferences): chosen watermark image path & range filter.
  const [imagePath, setImagePath] = useState<string | null>(null);
  const [pagesMode, setPagesMode] = useState<"all" | "ranges">("all");
  const [pagesText, setPagesText] = useState("");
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
        setPreviewPage(1);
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

  useIncomingFiles(WATERMARK_TOOL_ID, (files) => {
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

  const handlePickImage = async () => {
    if (running) return;
    playSound("click");
    try {
      const picked = await pickWatermarkImage();
      if (picked) {
        setImagePath(picked);
        setToolOption("watermark", { contentKind: "image", size: Math.max(opts.size, 140) });
      }
    } catch (err) {
      say({
        tone: "error",
        text: "Não consegui abrir a janela de imagens.",
        detail: err instanceof Error ? err.message : String(err),
      });
    }
  };

  const watermarkInput = useMemo<WatermarkInput | null>(() => {
    if (opts.contentKind === "text") {
      if (!opts.text.trim()) return null;
      return {
        content: { kind: "text", text: opts.text },
        opacity: opts.opacity,
        angle: opts.angle,
        size: opts.size,
        color: opts.color,
        position: opts.position,
        layer: opts.layer,
        pages: pagesMode === "ranges" && pagesText.trim() ? pagesText.trim() : null,
      };
    }
    if (!imagePath) return null;
    return {
      content: { kind: "image", path: imagePath },
      opacity: opts.opacity,
      angle: opts.angle,
      size: opts.size,
      color: opts.color,
      position: opts.position,
      layer: opts.layer,
      pages: pagesMode === "ranges" && pagesText.trim() ? pagesText.trim() : null,
    };
  }, [imagePath, opts, pagesMode, pagesText]);

  const previewStamp = useMemo<StampInput | null>(
    () => (watermarkInput ? { kind: "watermark", ...watermarkInput } : null),
    [watermarkInput],
  );

  const activeInfo = loadState.status === "ready" ? loadState.info : null;

  const isRangeError = Boolean(
    previewError &&
      (previewError.code === "range_empty" ||
        previewError.code === "range_invalid_part" ||
        previewError.code === "range_out_of_bounds" ||
        previewError.code === "range_reversed"),
  );

  const canSave = Boolean(activeInfo && watermarkInput && !running && !previewError);

  const handleSave = async () => {
    if (!activeInfo || !watermarkInput || runningRef.current || previewError) return;

    startedFromButtonRef.current = true;
    const suggested = suggestToolOutputPath(activeInfo.path, "marca-dagua");
    let output: string | null;
    try {
      output = await resolveSavePdfPath(suggested, (defaultPath) =>
        pickSavePdfPath(defaultPath, "Salvar PDF com marca d'água"),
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
      const report = await watermarkPdf({
        input: activeInfo.path,
        password: passwordRef.current,
        watermark: watermarkInput,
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
      if (parsed.code === "unsupported_text" || parsed.code === "invalid_image") {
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
        label: "Proteger com senha",
        icon: Lock,
        onClick: () => {
          playSound("click");
          openTool("protect-pdf", [result.output]);
        },
      },
      {
        label: "Aplicar em outro",
        icon: Stamp,
        onClick: () => {
          playSound("click");
          resetTool();
        },
      },
    ];

    return (
      <SuccessCard
        tone="success"
        title="Pronto! Marca d'água aplicada"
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
      icon={Stamp}
      title="Marca d'água"
      description="Coloque um texto ou uma imagem por cima ou por trás das páginas e confira tudo na prévia antes de salvar."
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
          <StampPreview
            docId={loadState.info.id}
            pages={loadState.info.pages}
            page={previewPage}
            onPageChange={setPreviewPage}
            stamp={previewStamp}
            emptyHint={
              opts.contentKind === "image"
                ? "Escolha uma imagem PNG ou JPEG ao lado para ver a prévia."
                : "Digite um texto ao lado para ver a marca d'água na página."
            }
            onErrorChange={setPreviewError}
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
          title="Arraste o PDF para aplicar marca d'água"
          subtitle="Você ajusta texto, imagem, opacidade, ângulo e posição vendo uma página real do seu PDF."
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
            submitLabel="Desbloquear para editar"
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

          {/* Content: text or image */}
          <section className="flex flex-col gap-4 rounded-2xl border bg-card p-5 shadow-xs">
            <div className="grid grid-cols-2 gap-2" role="radiogroup" aria-label="Tipo de marca d'água">
              <Button
                type="button"
                role="radio"
                aria-checked={opts.contentKind === "text"}
                variant={opts.contentKind === "text" ? "default" : "outline"}
                size="sm"
                disabled={running}
                data-testid="watermark-kind-text"
                onClick={() => {
                  playSound("click");
                  setToolOption("watermark", {
                    contentKind: "text",
                    size: Math.min(opts.size, 160),
                  });
                }}
              >
                <Type className="size-4" aria-hidden="true" />
                Texto
              </Button>
              <Button
                type="button"
                role="radio"
                aria-checked={opts.contentKind === "image"}
                variant={opts.contentKind === "image" ? "default" : "outline"}
                size="sm"
                disabled={running}
                data-testid="watermark-kind-image"
                onClick={() => {
                  playSound("click");
                  setToolOption("watermark", {
                    contentKind: "image",
                    size: Math.max(opts.size, 140),
                  });
                }}
              >
                <ImageIcon className="size-4" aria-hidden="true" />
                Imagem
              </Button>
            </div>

            {opts.contentKind === "text" ? (
              <div className="flex flex-col gap-3">
                <div className="flex flex-col gap-1.5">
                  <Label htmlFor="watermark-text-input">Texto da marca d'água</Label>
                  <Input
                    id="watermark-text-input"
                    data-testid="watermark-text-input"
                    value={opts.text}
                    disabled={running}
                    placeholder="Ex.: CONFIDENCIAL"
                    onChange={(e) => setToolOption("watermark", { text: e.currentTarget.value })}
                  />
                </div>

                {/* Presets */}
                <div className="flex flex-wrap items-center gap-1.5">
                  {TEXT_PRESETS.map((preset) => (
                    <Button
                      key={preset}
                      type="button"
                      size="xs"
                      variant={opts.text === preset ? "secondary" : "outline"}
                      disabled={running}
                      data-testid={`watermark-preset-${preset}`}
                      onClick={() => {
                        playSound("click");
                        setToolOption("watermark", { text: preset });
                      }}
                    >
                      {preset}
                    </Button>
                  ))}
                </div>

                {/* UnsupportedText helpful banner */}
                {previewError?.code === "unsupported_text" ? (
                  <div
                    role="alert"
                    data-testid="watermark-unsupported-text"
                    className="flex flex-col gap-2 rounded-xl border border-destructive/35 bg-destructive/[0.06] p-3 text-xs"
                  >
                    <p className="font-medium text-destructive">
                      {previewError.detail
                        ? `Esses caracteres não existem na fonte de texto: “${previewError.detail}”.`
                        : "Esse texto tem caracteres que a fonte do carimbo não suporta."}
                    </p>
                    <p className="text-muted-foreground">
                      Para usar esse texto, salve como imagem PNG e escolha a opção de imagem.
                    </p>
                    <div>
                      <Button
                        type="button"
                        size="xs"
                        variant="outline"
                        onClick={() => setToolOption("watermark", { contentKind: "image" })}
                      >
                        <ImageIcon className="size-3.5" aria-hidden="true" />
                        Trocar para imagem
                      </Button>
                    </div>
                  </div>
                ) : null}

                {/* Color picker */}
                <div className="flex flex-col gap-1.5">
                  <Label>Cor do texto</Label>
                  <div className="flex flex-wrap items-center gap-2">
                    {COLOR_SWATCHES.map((swatch) => (
                      <button
                        key={swatch.hex}
                        type="button"
                        aria-label={swatch.label}
                        title={swatch.label}
                        disabled={running}
                        onClick={() => setToolOption("watermark", { color: swatch.hex })}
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
                        onChange={(e) => setToolOption("watermark", { color: e.currentTarget.value })}
                        className="size-4 cursor-pointer border-0 bg-transparent p-0"
                      />
                      <span className="font-mono uppercase">{opts.color}</span>
                    </label>
                  </div>
                </div>
              </div>
            ) : (
              <div className="flex flex-col gap-2.5">
                <Label>Imagem (PNG ou JPEG)</Label>
                <div className="flex items-center gap-2">
                  <div
                    className="min-w-0 flex-1 truncate rounded-lg border bg-muted/35 px-3 py-2 text-xs text-muted-foreground"
                    title={imagePath ?? undefined}
                  >
                    {imagePath ? splitPath(imagePath).fileName || imagePath : "Nenhuma imagem escolhida"}
                  </div>
                  <Button
                    type="button"
                    variant="outline"
                    size="sm"
                    disabled={running}
                    data-testid="watermark-pick-image"
                    onClick={() => void handlePickImage()}
                  >
                    <ImageIcon className="size-4" aria-hidden="true" />
                    {imagePath ? "Trocar" : "Escolher"}
                  </Button>
                </div>
                {previewError?.code === "invalid_image" ? (
                  <p role="alert" className="text-xs font-medium text-destructive">
                    {formatPdfToolError(previewError).text}
                  </p>
                ) : null}
              </div>
            )}
          </section>

          {/* Appearance sliders */}
          <section className="flex flex-col gap-4 rounded-2xl border bg-card p-5 shadow-xs">
            <div className="flex flex-col gap-2">
              <div className="flex items-center justify-between text-xs">
                <Label>Opacidade</Label>
                <span className="font-medium text-muted-foreground tabular-nums">
                  {Math.round(opts.opacity * 100)}%
                </span>
              </div>
              <Slider
                min={5}
                max={100}
                step={5}
                disabled={running}
                value={[Math.round(opts.opacity * 100)]}
                onValueChange={([v]) => setToolOption("watermark", { opacity: v / 100 })}
              />
            </div>

            <div className="flex flex-col gap-2">
              <div className="flex items-center justify-between text-xs">
                <Label>Ângulo</Label>
                <div className="flex items-center gap-1">
                  {([-45, 0, 45] as const).map((deg) => (
                    <button
                      key={deg}
                      type="button"
                      disabled={running}
                      onClick={() => setToolOption("watermark", { angle: deg })}
                      className={cn(
                        "rounded px-1.5 py-0.5 text-[11px] tabular-nums transition-colors",
                        opts.angle === deg
                          ? "bg-primary/15 font-semibold text-primary"
                          : "text-muted-foreground hover:bg-muted",
                      )}
                    >
                      {deg}°
                    </button>
                  ))}
                  <span className="ml-1 min-w-10 text-right font-medium text-muted-foreground tabular-nums">
                    {opts.angle}°
                  </span>
                </div>
              </div>
              <Slider
                min={-180}
                max={180}
                step={5}
                disabled={running}
                value={[opts.angle]}
                onValueChange={([v]) => setToolOption("watermark", { angle: v })}
              />
            </div>

            <div className="flex flex-col gap-2">
              <div className="flex items-center justify-between text-xs">
                <Label>{opts.contentKind === "text" ? "Tamanho da fonte" : "Tamanho da imagem"}</Label>
                <span className="font-medium text-muted-foreground tabular-nums">
                  {Math.round(opts.size)} pt
                </span>
              </div>
              <Slider
                min={opts.contentKind === "text" ? 12 : 40}
                max={opts.contentKind === "text" ? 160 : 480}
                step={opts.contentKind === "text" ? 2 : 10}
                disabled={running}
                value={[Math.round(opts.size)]}
                onValueChange={([v]) => setToolOption("watermark", { size: v })}
              />
            </div>
          </section>

          {/* Position (3x3 + Tiled), Layer & Pages */}
          <section className="flex flex-col gap-4 rounded-2xl border bg-card p-5 shadow-xs">
            <div className="flex flex-col gap-2">
              <Label>Posição na página</Label>
              <div className="flex flex-wrap items-start gap-3">
                <div
                  role="radiogroup"
                  aria-label="Grade de posição 3 por 3"
                  data-testid="watermark-position-grid"
                  className="grid w-32 grid-cols-3 gap-1.5 rounded-xl border bg-muted/40 p-2"
                >
                  {POSITION_GRID.map((pos) => {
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
                        data-testid={`wm-pos-${pos.id}`}
                        onClick={() => {
                          playSound("click");
                          setToolOption("watermark", { position: pos.id });
                        }}
                        className={cn(
                          "grid h-7 place-items-center rounded-md border transition-colors outline-none focus-visible:ring-2 focus-visible:ring-ring",
                          active
                            ? "border-primary bg-primary text-primary-foreground"
                            : "border-border/80 bg-background hover:border-foreground/30",
                        )}
                      >
                        <span
                          aria-hidden="true"
                          className={cn(
                            "size-2 rounded-full",
                            active ? "bg-primary-foreground" : "bg-muted-foreground/50",
                          )}
                        />
                      </button>
                    );
                  })}
                </div>

                <Button
                  type="button"
                  variant={opts.position === "tiled" ? "default" : "outline"}
                  size="sm"
                  disabled={running}
                  data-testid="wm-pos-tiled"
                  onClick={() => {
                    playSound("click");
                    setToolOption("watermark", {
                      position: opts.position === "tiled" ? "center" : "tiled",
                    });
                  }}
                >
                  <Grid3X3 className="size-4" aria-hidden="true" />
                  Repetir na página
                </Button>
              </div>
            </div>

            <div className="flex flex-col gap-2">
              <Label>Camada</Label>
              <div className="grid grid-cols-2 gap-2" role="radiogroup" aria-label="Camada da marca d'água">
                <Button
                  type="button"
                  role="radio"
                  aria-checked={opts.layer === "over"}
                  variant={opts.layer === "over" ? "secondary" : "outline"}
                  size="sm"
                  disabled={running}
                  className={cn(opts.layer === "over" && "border-primary bg-primary/12")}
                  onClick={() => setToolOption("watermark", { layer: "over" })}
                >
                  <Layers className="size-3.5" aria-hidden="true" />
                  Na frente
                </Button>
                <Button
                  type="button"
                  role="radio"
                  aria-checked={opts.layer === "under"}
                  variant={opts.layer === "under" ? "secondary" : "outline"}
                  size="sm"
                  disabled={running}
                  className={cn(opts.layer === "under" && "border-primary bg-primary/12")}
                  onClick={() => setToolOption("watermark", { layer: "under" })}
                >
                  <Layers className="size-3.5" aria-hidden="true" />
                  Atrás do conteúdo
                </Button>
              </div>
            </div>

            <div className="flex flex-col gap-2">
              <Label>Páginas</Label>
              <div className="flex items-center gap-2">
                <Button
                  type="button"
                  size="xs"
                  variant={pagesMode === "all" ? "secondary" : "outline"}
                  disabled={running}
                  onClick={() => setPagesMode("all")}
                >
                  Todas ({formatCount(loadState.info.pages.length)})
                </Button>
                <Button
                  type="button"
                  size="xs"
                  variant={pagesMode === "ranges" ? "secondary" : "outline"}
                  disabled={running}
                  onClick={() => setPagesMode("ranges")}
                >
                  Intervalos
                </Button>
              </div>
              {pagesMode === "ranges" ? (
                <div className="flex flex-col gap-1">
                  <Input
                    value={pagesText}
                    disabled={running}
                    placeholder="Ex.: 1-3, 5-"
                    aria-invalid={isRangeError ? true : undefined}
                    onChange={(e) => setPagesText(e.currentTarget.value)}
                  />
                  {isRangeError && previewError ? (
                    <p role="alert" className="text-xs font-medium text-destructive">
                      {formatRangeError(previewError)}
                    </p>
                  ) : null}
                </div>
              ) : null}
            </div>
          </section>

          {/* Save / progress */}
          <section className="flex flex-col gap-3 rounded-2xl border bg-card p-5 shadow-xs">
            {running ? (
              <div className="flex flex-col gap-2.5">
                <div className="flex items-center justify-between text-xs text-muted-foreground tabular-nums">
                  <span>
                    {progress?.phase === "saving"
                      ? "Salvando o PDF…"
                      : progress
                        ? `Aplicando marca d'água… ${formatCount(progress.done)} de ${formatCount(progress.total)}`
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
                  Vou pedir onde salvar o novo PDF.
                </span>
                <AnimateIcon animateOnHover asChild>
                  <Button
                    type="button"
                    size="lg"
                    disabled={!canSave}
                    data-testid="watermark-submit-button"
                    onBlur={() => {
                      startedFromButtonRef.current = false;
                    }}
                    onClick={() => void handleSave()}
                  >
                    <Stamp />
                    Aplicar marca d'água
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
