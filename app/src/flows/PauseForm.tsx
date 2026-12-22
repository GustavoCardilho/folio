import { useRef, useState } from "react";

import { Button } from "@/components/ui/button";
import { basenameOfPath } from "@/folio/chat-logic";
import { PasswordField, type PasswordFieldHandle } from "@/tools/pdf-tool/PasswordPrompt";
import { errorText } from "./client";
import { useFlows } from "./flows";
import { MIN_PROTECT_PASSWORD_LEN, type PauseRequest } from "./types";

/**
 * The question a run is waiting on, asked where the user is. A password lives
 * in its field and goes straight to the answer: never in state, never kept.
 */
export function PauseForm({ request }: { request: PauseRequest }) {
  const { answer } = useFlows();
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const first = useRef<PasswordFieldHandle>(null);
  const again = useRef<PasswordFieldHandle>(null);

  const send = async (value: Parameters<typeof answer>[2]) => {
    setBusy(true);
    setError(null);
    try {
      await answer(request.run_id, request.pause_id, value);
    } catch (err) {
      setError(errorText(err));
      setBusy(false);
    }
  };

  if (request.kind === "approval") {
    const names = request.items.map((item) => item.name);
    return (
      <div className="flex flex-col gap-2.5">
        <p className="text-sm font-medium text-pretty">{request.message.trim() || "Posso continuar?"}</p>
        {names.length > 0 ? (
          <p className="line-clamp-3 text-xs break-words text-muted-foreground">
            {names.slice(0, 6).join(", ")}
            {names.length > 6 ? ` e mais ${names.length - 6}` : ""}
          </p>
        ) : null}
        <div className="flex flex-wrap gap-2">
          <Button size="sm" disabled={busy} onClick={() => void send({ kind: "approval", approved: true })}>
            Aprovar
          </Button>
          <Button
            size="sm"
            variant="outline"
            disabled={busy}
            onClick={() => void send({ kind: "approval", approved: false })}
          >
            Recusar
          </Button>
        </div>
        {error ? <p role="alert" className="text-xs text-destructive">{error}</p> : null}
      </div>
    );
  }

  const isNew = request.password_kind === "protect";
  const submit = () => {
    const password = first.current?.getValue() ?? "";
    if (isNew && password.length < MIN_PROTECT_PASSWORD_LEN) {
      setError(errorText({ code: "password_too_short" }));
      return;
    }
    if (!password) {
      setError("Digite a senha.");
      return;
    }
    if (isNew && password !== again.current?.getValue()) {
      setError("As duas senhas estão diferentes.");
      return;
    }
    first.current?.clear();
    again.current?.clear();
    void send({ kind: "password", password });
  };
  return (
    <form
      className="flex flex-col gap-2.5"
      onSubmit={(event) => {
        event.preventDefault();
        submit();
      }}
    >
      <p className="text-sm font-medium text-pretty">
        {isNew
          ? "Qual senha você quer pôr nos PDFs?"
          : `Qual é a senha de ${request.file ? basenameOfPath(request.file) : "este PDF"}?`}
      </p>
      <PasswordField ref={first} label={isNew ? "Senha nova" : "Senha"} error={error} disabled={busy} />
      {isNew ? <PasswordField ref={again} label="A mesma senha, de novo" placeholder="Repita a senha" disabled={busy} /> : null}
      <p className="text-xs text-muted-foreground">
        {isNew ? "Guarde bem: não dá para recuperar. O Folio não guarda." : "Só vale para esta rodada. O Folio não guarda."}
      </p>
      <div className="flex flex-wrap gap-2">
        <Button type="submit" size="sm" disabled={busy}>
          Continuar
        </Button>
        <Button
          type="button"
          size="sm"
          variant="ghost"
          disabled={busy}
          onClick={() => {
            first.current?.clear();
            again.current?.clear();
            void send({ kind: "password", password: null });
          }}
        >
          Não quero dizer
        </Button>
      </div>
    </form>
  );
}
