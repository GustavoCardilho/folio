import {
  forwardRef,
  useEffect,
  useId,
  useImperativeHandle,
  useRef,
  useState,
  type FormEvent,
} from "react";
import { Eye, EyeOff, KeyRound, Lock, ShieldAlert } from "lucide-react";

import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import { cn } from "@/lib/utils";

export interface PasswordFieldHandle {
  /** Read the current DOM input value without storing it in React state. */
  getValue: () => string;
  /** Wipe the DOM input value immediately. */
  clear: () => void;
  focus: () => void;
  select: () => void;
}

export interface PasswordFieldProps {
  label: string;
  placeholder?: string;
  error?: string | null;
  disabled?: boolean;
  autoFocus?: boolean;
  /** Fired only with a boolean (non-empty) so the password string never enters React state. */
  onHasValueChange?: (hasValue: boolean) => void;
  onChange?: () => void;
  id?: string;
  className?: string;
  inputTestId?: string;
}

/**
 * Uncontrolled password input with show/hide toggle and autofill disabled.
 * Keeps the secret strictly in the DOM input element (never React state) and
 * wipes it on unmount.
 */
export const PasswordField = forwardRef<PasswordFieldHandle, PasswordFieldProps>(
  function PasswordField(
    {
      label,
      placeholder = "Digite a senha",
      error,
      disabled = false,
      autoFocus = false,
      onHasValueChange,
      onChange,
      id,
      className,
      inputTestId,
    },
    ref,
  ) {
    const generatedId = useId();
    const fieldId = id ?? generatedId;
    const errorId = `${fieldId}-error`;
    const inputRef = useRef<HTMLInputElement>(null);
    const [visible, setVisible] = useState(false);

    useImperativeHandle(ref, () => ({
      getValue: () => inputRef.current?.value ?? "",
      clear: () => {
        if (inputRef.current) inputRef.current.value = "";
        onHasValueChange?.(false);
      },
      focus: () => inputRef.current?.focus(),
      select: () => {
        inputRef.current?.focus();
        inputRef.current?.select();
      },
    }));

    // Always wipe the DOM input on unmount so no secret lingers in memory.
    useEffect(() => {
      const el = inputRef.current;
      return () => {
        if (el) el.value = "";
      };
    }, []);

    useEffect(() => {
      if (autoFocus) inputRef.current?.focus();
    }, [autoFocus]);

    return (
      <div className={cn("flex flex-col gap-1.5", className)}>
        <Label htmlFor={fieldId}>{label}</Label>
        <div className="relative">
          <Input
            ref={inputRef}
            id={fieldId}
            data-testid={inputTestId}
            type={visible ? "text" : "password"}
            placeholder={placeholder}
            disabled={disabled}
            autoComplete="off"
            autoCorrect="off"
            autoCapitalize="off"
            spellCheck={false}
            data-lpignore="true"
            data-1p-ignore="true"
            aria-invalid={error ? true : undefined}
            aria-describedby={error ? errorId : undefined}
            className="pr-10"
            onChange={(e) => {
              onHasValueChange?.(e.currentTarget.value.length > 0);
              onChange?.();
            }}
          />
          <Button
            type="button"
            variant="ghost"
            size="icon-xs"
            disabled={disabled}
            aria-label={visible ? "Esconder senha" : "Mostrar senha"}
            aria-pressed={visible}
            onClick={() => setVisible((v) => !v)}
            className="absolute top-1/2 right-1.5 -translate-y-1/2 text-muted-foreground hover:text-foreground"
          >
            {visible ? <EyeOff className="size-4" /> : <Eye className="size-4" />}
          </Button>
        </div>
        {error ? (
          <p id={errorId} role="alert" className="text-xs font-medium text-destructive">
            {error}
          </p>
        ) : null}
      </div>
    );
  },
);

export type PasswordPromptMode = "locked" | "restricted" | "current";

export interface PasswordPromptProps {
  mode?: PasswordPromptMode;
  fileName?: string;
  /** Inline error (e.g. wrong password). Keeps the field visible so the user can retry. */
  error?: string | null;
  busy?: boolean;
  submitLabel?: string;
  /** Optional custom description overriding the mode default. */
  description?: string;
  /** Called with the entered password; never stored in React state by this component. */
  onSubmit: (password: string) => void | Promise<void>;
  /** Optional cancel/change-file action. */
  onCancel?: () => void;
  cancelLabel?: string;
  /** Compact variant fits comfortably inside the side panel. */
  compact?: boolean;
  className?: string;
}

const MODE_COPY: Record<
  PasswordPromptMode,
  { title: string; description: string; label: string; submit: string }
> = {
  locked: {
    title: "Esse PDF pede senha",
    description: "Digite a senha do arquivo para abrir. O Folio não salva nem registra sua senha.",
    label: "Senha do PDF",
    submit: "Abrir PDF",
  },
  restricted: {
    title: "Esse PDF tem permissões bloqueadas",
    description:
      "Ele abre sem senha, mas precisa da senha de permissões para salvar uma cópia desbloqueada.",
    label: "Senha de permissões",
    submit: "Desbloquear",
  },
  current: {
    title: "Esse PDF já tem senha",
    description: "Digite a senha atual para poder definir uma nova senha.",
    label: "Senha atual",
    submit: "Continuar",
  },
};

/**
 * Shared password form used by the PDF reader, split, protect, unlock and
 * upcoming editing tools.
 */
export function PasswordPrompt({
  mode = "locked",
  fileName,
  error,
  busy = false,
  submitLabel,
  description,
  onSubmit,
  onCancel,
  cancelLabel = "Escolher outro arquivo",
  compact = false,
  className,
}: PasswordPromptProps) {
  const fieldRef = useRef<PasswordFieldHandle>(null);
  const [hasValue, setHasValue] = useState(false);
  const copy = MODE_COPY[mode];

  // When a wrong password error comes back, select the input so the user can retype immediately.
  useEffect(() => {
    if (error) {
      fieldRef.current?.select();
    }
  }, [error]);

  function handleSubmit(e: FormEvent<HTMLFormElement>) {
    e.preventDefault();
    if (busy) return;
    const pwd = fieldRef.current?.getValue() ?? "";
    if (pwd.length === 0) return;
    void onSubmit(pwd);
  }

  const Icon = mode === "restricted" ? ShieldAlert : mode === "current" ? KeyRound : Lock;

  return (
    <form
      onSubmit={handleSubmit}
      autoComplete="off"
      data-testid="password-prompt"
      data-mode={mode}
      className={cn(
        "flex w-full flex-col gap-4 rounded-2xl border bg-card shadow-xs",
        compact ? "max-w-sm p-5" : "max-w-md p-6",
        className,
      )}
    >
      <div className="flex items-start gap-3">
        <span
          aria-hidden="true"
          className="grid size-10 shrink-0 place-items-center rounded-xl bg-primary/10 text-primary"
        >
          <Icon className="size-5" />
        </span>
        <div className="min-w-0 flex-1">
          <h2 className="font-heading text-lg font-semibold tracking-tight text-balance">
            {copy.title}
          </h2>
          {fileName ? (
            <p className="mt-0.5 truncate text-xs font-medium text-muted-foreground" title={fileName}>
              {fileName}
            </p>
          ) : null}
          <p className="mt-1 text-sm text-pretty text-muted-foreground">
            {description ?? copy.description}
          </p>
        </div>
      </div>

      <PasswordField
        ref={fieldRef}
        label={copy.label}
        error={error}
        disabled={busy}
        autoFocus
        onHasValueChange={setHasValue}
        inputTestId="password-prompt-input"
      />

      <div className="flex flex-wrap items-center gap-2 pt-1">
        <Button type="submit" disabled={busy || !hasValue} data-testid="password-prompt-submit">
          {busy ? "Verificando…" : (submitLabel ?? copy.submit)}
        </Button>
        {onCancel ? (
          <Button type="button" variant="ghost" disabled={busy} onClick={onCancel}>
            {cancelLabel}
          </Button>
        ) : null}
      </div>
    </form>
  );
}
