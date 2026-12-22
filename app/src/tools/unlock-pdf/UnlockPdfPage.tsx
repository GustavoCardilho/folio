import { useCallback, useRef, useState } from "react";
import { AnimateIcon } from "@animate-ui/react/icons";
import { CheckCircle2, CircleAlert, FileText, MessageCircle } from "lucide-react";

import { pdfInfo, pickSavePdfPath, revealFile, unlockPdf } from "@/api";
import { useIncomingFiles, useWorkInProgress } from "@/app/navigation";
import { FolderOpen } from "@/components/animate-ui/icons/folder-open";
import { LockOpen } from "@/components/animate-ui/icons/lock-open";
import { SuccessCard, type SuccessCardAction, type SuccessCardFact } from "@/components/SuccessCard";
import { Button } from "@/components/ui/button";
import { useAskFolio } from "@/folio/chat";
import { useFolio } from "@/folio/folio";
import { usePanel } from "@/panel/panel";
import { copy as mergeCopy, formatBytes } from "@/tools/merge-pdf/copy";
import { resolveSavePdfPath, splitPath } from "@/tools/merge-pdf/list";
import {
  formatPdfToolError,
  parsePdfToolError,
  signedInputWarning,
  suggestToolOutputPath,
} from "@/tools/pdf-tool/errors";
import { PasswordPrompt } from "@/tools/pdf-tool/PasswordPrompt";
import { PdfDropZone, PdfFileBar, usePdfFileDrop } from "@/tools/pdf-tool/PdfFilePicker";
import { PdfToolShell } from "@/tools/pdf-tool/PdfToolShell";
import { SignedWarning } from "@/tools/pdf-tool/SignedWarning";
import type { SecurityReport } from "@/tools/pdf-tool/types";

export const UNLOCK_TOOL_ID = "unlock-pdf";

type UnlockState =
  | { status: "empty" }
  | { status: "inspecting"; path: string }
  | {
      status: "needs_password";
      path: string;
      bytes: number;
      mode: "locked" | "restricted";
      error: string | null;
      signed: boolean;
    }
  | { status: "open_ready"; path: string; pages: number; bytes: number; signed: boolean }
  | { status: "not_encrypted"; path: string; pages: number; bytes: number }
  | { status: "error"; path: string; message: string };

/**
 * Desbloquear PDF: removes password protection or permission restrictions using
 * the user's password (never breaks passwords) and saves an unlocked copy.
 */
export function UnlockPdfPage() {
  const { say, playSound } = useFolio();
  const askFolioWithFile = useAskFolio();
  const { openDocument } = usePanel();

  const [state, setState] = useState<UnlockState>({ status: "empty" });
  const [isDragging, setIsDragging] = useState(false);
  const [focusDropSeq, setFocusDropSeq] = useState(0);
  const [running, setRunning] = useState(false);
  const [result, setResult] = useState<SecurityReport | null>(null);
  const [shouldFocusResult, setShouldFocusResult] = useState(false);
  const startedFromButtonRef = useRef(false);

  const loadFile = useCallback(async (path: string) => {
    setResult(null);
    setShouldFocusResult(false);
    setState({ status: "inspecting", path });

    try {
      const info = await pdfInfo(path, null);
      if (info.encryption === "locked") {
        setState({
          status: "needs_password",
          path,
          bytes: info.bytes,
          mode: "locked",
          error: null,
          signed: info.signed === true,
        });
        return;
      }
      if (info.encryption === "none") {
        setState({
          status: "not_encrypted",
          path,
          pages: info.pages ?? 0,
          bytes: info.bytes,
        });
        return;
      }

      setState({
        status: "open_ready",
        path,
        pages: info.pages ?? 0,
        bytes: info.bytes,
        signed: info.signed === true,
      });
    } catch (err) {
      const parsed = parsePdfToolError(err);
      setState({ status: "error", path, message: formatPdfToolError(parsed).text });
    }
  }, []);

  useIncomingFiles(UNLOCK_TOOL_ID, (files) => {
    if (files[0]) void loadFile(files[0]);
  });

  useWorkInProgress((state.status !== "empty" && !result) || running);

  usePdfFileDrop((path) => void loadFile(path), setIsDragging, running);

  const resetTool = () => {
    setResult(null);
    setShouldFocusResult(false);
    setState({ status: "empty" });
    setFocusDropSeq((n) => n + 1);
  };

  const runUnlock = async (
    path: string,
    bytes: number,
    password: string | null,
    mode: "locked" | "restricted" = "locked",
  ) => {
    if (running) return;
    startedFromButtonRef.current = true;

    const suggested = suggestToolOutputPath(path, "desbloqueado");
    let output: string | null;
    try {
      output = await resolveSavePdfPath(suggested, (defaultPath) =>
        pickSavePdfPath(defaultPath, "Salvar PDF desbloqueado"),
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

    setRunning(true);
    try {
      const report = await unlockPdf({
        input: path,
        password,
        output,
        replace: true,
      });
      setShouldFocusResult(startedFromButtonRef.current);
      setResult(report);
      playSound("success");
      if (report.signedInput) {
        say({ tone: "warning", text: signedInputWarning(path) });
      }
    } catch (err) {
      const parsed = parsePdfToolError(err);
      if (parsed.code === "wrong_password") {
        setState((prev) => ({
          status: "needs_password",
          path,
          bytes,
          mode,
          error:
            mode === "restricted"
              ? "Senha de permissões incorreta. Tente de novo."
              : "Senha incorreta. Tente de novo.",
          signed:
            prev.status === "needs_password" || prev.status === "open_ready" ? prev.signed : false,
        }));
        return;
      }
      if (parsed.code === "encrypted") {
        setState((prev) => ({
          status: "needs_password",
          path,
          bytes,
          mode: "locked",
          error: null,
          signed:
            prev.status === "needs_password" || prev.status === "open_ready" ? prev.signed : false,
        }));
        return;
      }
      if (parsed.code === "restricted") {
        setState((prev) => ({
          status: "needs_password",
          path,
          bytes,
          mode: "restricted",
          error: null,
          signed:
            prev.status === "needs_password" || prev.status === "open_ready" ? prev.signed : false,
        }));
        return;
      }
      if (parsed.code === "not_encrypted") {
        setState((prev) => ({
          status: "not_encrypted",
          path,
          pages: prev.status === "open_ready" ? prev.pages : 0,
          bytes,
        }));
        return;
      }
      const msg = formatPdfToolError(parsed);
      say({ tone: msg.tone, text: msg.text, detail: msg.detail });
    } finally {
      startedFromButtonRef.current = false;
      setRunning(false);
    }
  };

  const renderSuccess = () => {
    if (!result) return null;
    const { fileName, folder } = splitPath(result.output);
    const facts: SuccessCardFact[] = [
      { value: mergeCopy.pageCount(result.pages) },
      { value: formatBytes(result.bytes) },
    ];
    if (folder) {
      facts.push({ label: "Pasta", value: folder, title: result.output });
    }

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
        label: "Perguntar ao Folio",
        icon: MessageCircle,
        onClick: () => {
          askFolioWithFile(result.output);
        },
      },
      {
        label: "Desbloquear outro",
        icon: LockOpen,
        onClick: () => {
          playSound("click");
          resetTool();
        },
      },
    ];

    return (
      <SuccessCard
        tone="success"
        title="Pronto! Cópia desbloqueada salva"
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

  return (
    <PdfToolShell
      icon={LockOpen}
      title="Desbloquear PDF"
      description="Informe a senha para salvar uma cópia sem proteção. O Folio precisa da senha certa — ele não quebra senhas."
      layout="stack"
      fileBar={
        !result && state.status !== "empty" && state.status !== "inspecting" ? (
          <PdfFileBar
            path={state.path}
            pages={
              state.status === "open_ready" || state.status === "not_encrypted"
                ? state.pages
                : null
            }
            bytes={state.status === "error" ? null : state.bytes}
            locked={state.status === "needs_password"}
            busy={running}
            onChangeFile={(next) => void loadFile(next)}
            onClear={resetTool}
          />
        ) : null
      }
    >
      {result ? (
        renderSuccess()
      ) : state.status === "empty" ? (
        <PdfDropZone
          isDragging={isDragging}
          onPickFile={(path) => void loadFile(path)}
          title="Arraste o PDF protegido para cá"
          subtitle="Você digita a senha e o Folio salva uma cópia livre para ler, mesclar ou converter."
          focusTrigger={focusDropSeq}
        />
      ) : state.status === "inspecting" ? (
        <div className="rounded-2xl border bg-card p-8 text-center text-sm text-muted-foreground">
          Lendo o PDF…
        </div>
      ) : state.status === "needs_password" ? (
        <div className="flex flex-col items-center gap-4 py-2">
          {state.signed ? <SignedWarning className="w-full max-w-md" /> : null}
          <PasswordPrompt
            mode={state.mode}
            fileName={splitPath(state.path).fileName || state.path}
            error={state.error}
            busy={running}
            description={
              state.mode === "restricted"
                ? "Esse PDF abre sem senha, mas tem permissões bloqueadas. Digite a senha de permissões para salvar uma cópia liberada."
                : "Digite a senha atual para salvar uma cópia sem proteção. O Folio não quebra senhas."
            }
            submitLabel={running ? "Desbloqueando…" : "Salvar cópia desbloqueada"}
            onSubmit={(pwd) => runUnlock(state.path, state.bytes, pwd, state.mode)}
            onCancel={resetTool}
          />
        </div>
      ) : state.status === "open_ready" ? (
        <div
          data-testid="unlock-open-ready"
          className="flex flex-col gap-4 rounded-2xl border bg-card p-6 shadow-xs"
        >
          {state.signed ? <SignedWarning /> : null}
          <div className="flex flex-col gap-1">
            <h2 className="font-heading text-lg font-semibold tracking-tight">
              Esse PDF abre sem senha
            </h2>
            <p className="text-sm text-pretty text-muted-foreground">
              Ele pode ter restrições de permissão (como impressão ou cópia). Tente salvar uma cópia
              desbloqueada agora — se ele exigir senha de permissões, eu te peço em seguida.
            </p>
          </div>
          <div className="flex flex-wrap items-center gap-2 pt-1">
            <AnimateIcon animateOnHover asChild>
              <Button
                type="button"
                size="lg"
                disabled={running}
                data-testid="unlock-try-button"
                onBlur={() => {
                  startedFromButtonRef.current = false;
                }}
                onClick={() => void runUnlock(state.path, state.bytes, null, "restricted")}
              >
                <LockOpen />
                {running ? "Desbloqueando…" : "Salvar cópia desbloqueada"}
              </Button>
            </AnimateIcon>
            <Button
              type="button"
              variant="ghost"
              disabled={running}
              onClick={() =>
                setState({
                  status: "needs_password",
                  path: state.path,
                  bytes: state.bytes,
                  mode: "restricted",
                  error: null,
                  signed: state.signed,
                })
              }
            >
              Informar senha de permissões
            </Button>
          </div>
        </div>
      ) : state.status === "not_encrypted" ? (
        <div
          data-testid="unlock-not-encrypted"
          className="flex flex-col items-center gap-3 rounded-2xl border bg-card p-6 text-center shadow-xs"
        >
          <span className="grid size-11 place-items-center rounded-xl bg-success/15 text-success">
            <CheckCircle2 className="size-6" aria-hidden="true" />
          </span>
          <h2 className="font-heading text-lg font-semibold tracking-tight">
            Esse PDF já está desbloqueado
          </h2>
          <p className="max-w-md text-sm text-muted-foreground">
            Não há senha nem restrições nesse arquivo — você já pode usar ele direto no Folio.
          </p>
          <div className="flex flex-wrap items-center justify-center gap-2 pt-1">
            <Button
              type="button"
              onClick={() => {
                playSound("click");
                openDocument({ kind: "pdf", path: state.path });
              }}
            >
              <FileText className="size-4" />
              Ver PDF
            </Button>
            <Button type="button" variant="outline" onClick={resetTool}>
              Escolher outro PDF
            </Button>
          </div>
        </div>
      ) : (
        <div className="flex flex-col items-center gap-3 rounded-2xl border border-destructive/30 bg-destructive/[0.05] p-6 text-center">
          <CircleAlert className="size-6 text-destructive" aria-hidden="true" />
          <p className="text-sm font-medium">{state.message}</p>
          <Button type="button" variant="outline" size="sm" onClick={resetTool}>
            Escolher outro PDF
          </Button>
        </div>
      )}
    </PdfToolShell>
  );
}
