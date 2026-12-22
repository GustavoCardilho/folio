import { useCallback, useEffect, useRef, useState, type FormEvent } from "react";
import { AnimateIcon } from "@animate-ui/react/icons";
import { CircleAlert, FileText, ShieldAlert } from "lucide-react";

import { inspectPdf, pickSavePdfPath, protectPdf, revealFile } from "@/api";
import { useIncomingFiles } from "@/app/navigation";
import { useUnsavedWork } from "@/app/unsaved";
import { FolderOpen } from "@/components/animate-ui/icons/folder-open";
import { Lock } from "@/components/animate-ui/icons/lock";
import { SuccessCard, type SuccessCardAction, type SuccessCardFact } from "@/components/SuccessCard";
import { Button } from "@/components/ui/button";
import { useFolio } from "@/folio/folio";
import { usePanel } from "@/panel/panel";
import { copy as mergeCopy, formatBytes } from "@/tools/merge-pdf/copy";
import { resolveSavePdfPath, splitPath } from "@/tools/merge-pdf/list";
import {
  formatPdfToolError,
  MIN_PASSWORD_CHARS,
  parsePdfToolError,
  signedInputWarning,
  suggestToolOutputPath,
  validateNewPassword,
} from "@/tools/pdf-tool/errors";
import {
  PasswordField,
  PasswordPrompt,
  type PasswordFieldHandle,
} from "@/tools/pdf-tool/PasswordPrompt";
import { PdfDropZone, PdfFileBar, usePdfFileDrop } from "@/tools/pdf-tool/PdfFilePicker";
import { PdfToolShell } from "@/tools/pdf-tool/PdfToolShell";
import type { SecurityReport } from "@/tools/pdf-tool/types";

export const PROTECT_TOOL_ID = "protect-pdf";

type ProtectState =
  | { status: "empty" }
  | { status: "inspecting"; path: string }
  | { status: "needs_current"; path: string; bytes: number; error: string | null; checking: boolean }
  | { status: "error"; path: string; message: string }
  | { status: "ready"; path: string; pages: number; bytes: number; hadPassword: boolean };

/** Proteger PDF: AES-256 encryption with password confirmation and no recovery warning. */
export function ProtectPdfPage() {
  const { say, playSound } = useFolio();
  const { openDocument } = usePanel();

  const [state, setState] = useState<ProtectState>({ status: "empty" });
  const [isDragging, setIsDragging] = useState(false);
  const [focusDropSeq, setFocusDropSeq] = useState(0);
  const [running, setRunning] = useState(false);
  const [result, setResult] = useState<SecurityReport | null>(null);
  const [shouldFocusResult, setShouldFocusResult] = useState(false);

  // Only booleans and validation errors in state — passwords live strictly in refs/DOM inputs.
  const [hasNewPassword, setHasNewPassword] = useState(false);
  const [hasConfirm, setHasConfirm] = useState(false);
  const [passwordError, setPasswordError] = useState<string | null>(null);
  const [confirmError, setConfirmError] = useState<string | null>(null);

  const newPwdRef = useRef<PasswordFieldHandle>(null);
  const confirmPwdRef = useRef<PasswordFieldHandle>(null);
  const currentPwdRef = useRef<string | null>(null);
  const startedFromButtonRef = useRef(false);

  const wipeSecrets = useCallback(() => {
    currentPwdRef.current = null;
    newPwdRef.current?.clear();
    confirmPwdRef.current?.clear();
    setHasNewPassword(false);
    setHasConfirm(false);
    setPasswordError(null);
    setConfirmError(null);
  }, []);

  useEffect(() => wipeSecrets, [wipeSecrets]);

  const loadFile = useCallback(
    async (path: string, currentPassword: string | null = null, isRetry = false) => {
      if (isRetry) {
        setState((prev) =>
          prev.status === "needs_current" ? { ...prev, checking: true, error: null } : prev,
        );
      } else {
        wipeSecrets();
        setResult(null);
        setShouldFocusResult(false);
        setState({ status: "inspecting", path });
      }

      try {
        const summary = await inspectPdf(path, currentPassword);
        if (summary.problem === "encrypted") {
          setState({
            status: "needs_current",
            path,
            bytes: summary.bytes,
            error: null,
            checking: false,
          });
          return;
        }
        if (summary.problem === "wrong_password") {
          setState({
            status: "needs_current",
            path,
            bytes: summary.bytes,
            error: "Senha atual incorreta. Tente de novo.",
            checking: false,
          });
          return;
        }
        if (summary.problem === "missing" || summary.problem === "unreadable") {
          const msg = formatPdfToolError(
            parsePdfToolError({ code: summary.problem, path }),
          ).text;
          setState({ status: "error", path, message: msg });
          return;
        }

        currentPwdRef.current = currentPassword;
        setState({
          status: "ready",
          path,
          pages: summary.pages ?? 0,
          bytes: summary.bytes,
          hadPassword: currentPassword !== null,
        });
      } catch (err) {
        const parsed = parsePdfToolError(err);
        setState({ status: "error", path, message: formatPdfToolError(parsed).text });
      }
    },
    [wipeSecrets],
  );

  useIncomingFiles(PROTECT_TOOL_ID, (files) => {
    if (files[0]) void loadFile(files[0]);
  });

  useUnsavedWork((state.status !== "empty" && !result) || running);

  usePdfFileDrop((path) => void loadFile(path), setIsDragging, running);

  const resetTool = () => {
    wipeSecrets();
    setResult(null);
    setShouldFocusResult(false);
    setState({ status: "empty" });
    setFocusDropSeq((n) => n + 1);
  };

  const handleSubmit = async (e: FormEvent<HTMLFormElement>) => {
    e.preventDefault();
    if (state.status !== "ready" || running) return;

    const newPassword = newPwdRef.current?.getValue() ?? "";
    const confirmPassword = confirmPwdRef.current?.getValue() ?? "";
    const validation = validateNewPassword(newPassword, confirmPassword);
    if (!validation.ok) {
      if (validation.field === "password") {
        setPasswordError(validation.message);
        setConfirmError(null);
        newPwdRef.current?.focus();
      } else {
        setPasswordError(null);
        setConfirmError(validation.message);
        confirmPwdRef.current?.focus();
      }
      return;
    }

    setPasswordError(null);
    setConfirmError(null);

    const suggested = suggestToolOutputPath(state.path, "protegido");
    startedFromButtonRef.current = true;
    let output: string | null;
    try {
      output = await resolveSavePdfPath(suggested, (defaultPath) =>
        pickSavePdfPath(defaultPath, "Salvar PDF protegido"),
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
      const report = await protectPdf({
        input: state.path,
        currentPassword: currentPwdRef.current,
        newPassword,
        output,
        replace: true,
      });
      setShouldFocusResult(startedFromButtonRef.current);
      setResult(report);
      wipeSecrets();
      playSound("success");
      if (report.signedInput) {
        say({ tone: "warning", text: signedInputWarning(state.path) });
      }
    } catch (err) {
      const parsed = parsePdfToolError(err);
      if (parsed.code === "already_protected") {
        setState({
          status: "needs_current",
          path: state.path,
          bytes: state.bytes,
          error: null,
          checking: false,
        });
        return;
      }
      if (parsed.code === "weak_password") {
        setPasswordError(`Use pelo menos ${MIN_PASSWORD_CHARS} caracteres.`);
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
        label: "Proteger outro",
        icon: Lock,
        onClick: () => {
          playSound("click");
          resetTool();
        },
      },
    ];

    return (
      <SuccessCard
        tone="success"
        title="Pronto! PDF protegido com senha"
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
      icon={Lock}
      title="Proteger PDF"
      description="Coloque uma senha forte (AES-256) para proteger quem pode abrir o seu arquivo."
      layout="stack"
      fileBar={
        !result && state.status === "ready" ? (
          <PdfFileBar
            path={state.path}
            pages={state.pages}
            bytes={state.bytes}
            locked={state.hadPassword}
            busy={running}
            onChangeFile={(next) => void loadFile(next)}
            onClear={resetTool}
          />
        ) : !result && (state.status === "needs_current" || state.status === "error") ? (
          <PdfFileBar
            path={state.path}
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
          title="Arraste o PDF que você quer proteger"
          subtitle="Criptografia AES-256. O arquivo original continua intacto; vou pedir onde salvar a cópia protegida."
          focusTrigger={focusDropSeq}
        />
      ) : state.status === "inspecting" ? (
        <div className="rounded-2xl border bg-card p-8 text-center text-sm text-muted-foreground">
          Lendo o PDF…
        </div>
      ) : state.status === "needs_current" ? (
        <div className="flex justify-center py-2">
          <PasswordPrompt
            mode="current"
            fileName={splitPath(state.path).fileName || state.path}
            error={state.error}
            busy={state.checking}
            onSubmit={(pwd) => loadFile(state.path, pwd, true)}
            onCancel={resetTool}
          />
        </div>
      ) : state.status === "error" ? (
        <div className="flex flex-col items-center gap-3 rounded-2xl border border-destructive/30 bg-destructive/[0.05] p-6 text-center">
          <CircleAlert className="size-6 text-destructive" aria-hidden="true" />
          <p className="text-sm font-medium">{state.message}</p>
          <Button type="button" variant="outline" size="sm" onClick={resetTool}>
            Escolher outro PDF
          </Button>
        </div>
      ) : (
        <form
          onSubmit={(e) => void handleSubmit(e)}
          autoComplete="off"
          data-testid="protect-form"
          className="flex flex-col gap-5 rounded-2xl border bg-card p-6 shadow-xs"
        >
          <div className="flex flex-col gap-4">
            <PasswordField
              ref={newPwdRef}
              label="Nova senha"
              placeholder={`Pelo menos ${MIN_PASSWORD_CHARS} caracteres`}
              error={passwordError}
              disabled={running}
              autoFocus
              inputTestId="protect-new-password"
              onHasValueChange={setHasNewPassword}
              onChange={() => setPasswordError(null)}
            />
            <PasswordField
              ref={confirmPwdRef}
              label="Repita a senha"
              placeholder="Digite a mesma senha de novo"
              error={confirmError}
              disabled={running}
              inputTestId="protect-confirm-password"
              onHasValueChange={setHasConfirm}
              onChange={() => setConfirmError(null)}
            />
          </div>

          <div
            role="note"
            className="flex items-start gap-3 rounded-xl border border-warning/40 bg-warning/10 px-4 py-3 text-xs text-foreground"
          >
            <ShieldAlert className="mt-0.5 size-4 shrink-0 text-warning" aria-hidden="true" />
            <p className="text-pretty">
              <strong>Guarde bem essa senha: não dá para recuperar depois.</strong> O Folio não
              salva nem envia sua senha para lugar nenhum.
            </p>
          </div>

          <div className="flex flex-wrap items-center justify-between gap-3 pt-1">
            <span className="text-xs text-muted-foreground">
              Vou pedir onde salvar a cópia protegida.
            </span>
            <AnimateIcon animateOnHover asChild>
              <Button
                type="submit"
                size="lg"
                disabled={running || !hasNewPassword || !hasConfirm}
                data-testid="protect-submit-button"
                onBlur={() => {
                  startedFromButtonRef.current = false;
                }}
              >
                <Lock />
                {running ? "Protegendo…" : "Proteger PDF"}
              </Button>
            </AnimateIcon>
          </div>
        </form>
      )}
    </PdfToolShell>
  );
}
