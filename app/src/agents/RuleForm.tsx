import { useId, useRef, useState, type ReactNode } from "react";
import { ChevronDown } from "lucide-react";

import { pickOutputFolder } from "@/api";
import { useNavigationGuard } from "@/app/navigation";
import { Button } from "@/components/ui/button";
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuRadioGroup,
  DropdownMenuRadioItem,
  DropdownMenuTrigger,
} from "@/components/ui/dropdown-menu";
import { Input } from "@/components/ui/input";
import { ToggleGroup, ToggleGroupItem } from "@/components/ui/toggle-group";
import type { AgentId, AgentInfo } from "@/folio/agent-api";
import { useFolio } from "@/folio/folio";
import { flowValidate, type Flow } from "@/flows/api";
import { canBeDefault } from "./agents";
import {
  AGENT_WORDS,
  agentPhrase,
  flowFromRule,
  folderName,
  JOB_WORDS,
  missingInRule,
  problemInWords,
  sameRule,
  suggestedName,
  type Rule,
  type RuleAgent,
  type RuleField,
  type RuleWhen,
} from "./rules";
import { refusalInWords } from "./runs";

type StartChoice = "done" | "failed" | "folder" | "daily" | "manual";

const START_WORDS: Record<StartChoice, string> = {
  done: "uma tarefa terminar",
  failed: "uma tarefa falhar",
  folder: "um PDF chegar em uma pasta",
  daily: "der a hora, todo dia",
  manual: "eu pedir",
};

const startOf = (when: RuleWhen): StartChoice => (when.kind === "event" ? when.outcome : when.kind);

function whenFor(choice: StartChoice, old: RuleWhen): RuleWhen {
  switch (choice) {
    case "done":
    case "failed":
      return old.kind === "event"
        ? { ...old, outcome: choice }
        : { kind: "event", tools: [], outcome: choice, nameContains: "" };
    case "folder":
      return { kind: "folder", path: "" };
    case "daily":
      return { kind: "daily", at: "09:00" };
    case "manual":
      return { kind: "manual" };
  }
}

/** A choice in the middle of the sentence. */
function SentenceMenu<T extends string>({
  label,
  value,
  options,
  onChange,
}: {
  label: string;
  value: T;
  options: readonly { value: T; label: string; hint?: string }[];
  onChange: (value: T) => void;
}) {
  const current = options.find((o) => o.value === value)?.label ?? "";
  return (
    <DropdownMenu>
      <DropdownMenuTrigger asChild>
        <button
          type="button"
          aria-label={`${label}: ${current}`}
          className="inline-flex max-w-full items-center gap-1 rounded-lg border border-primary/40 bg-primary/8 px-2 py-0.5 text-left font-medium outline-none hover:bg-primary/14 focus-visible:ring-3 focus-visible:ring-ring/50"
        >
          {current}
          <ChevronDown className="size-3.5 shrink-0 text-muted-foreground" aria-hidden="true" />
        </button>
      </DropdownMenuTrigger>
      <DropdownMenuContent align="start" className="w-auto min-w-56">
        <DropdownMenuRadioGroup value={value} onValueChange={(v) => onChange(v as T)}>
          {options.map((option) => (
            <DropdownMenuRadioItem key={option.value} value={option.value}>
              <span>{option.label}</span>
              {option.hint ? <span className="text-xs text-muted-foreground">{option.hint}</span> : null}
            </DropdownMenuRadioItem>
          ))}
        </DropdownMenuRadioGroup>
      </DropdownMenuContent>
    </DropdownMenu>
  );
}

function Field({ label, htmlFor, hint, children }: { label: string; htmlFor?: string; hint?: string; children: ReactNode }) {
  return (
    <div>
      {htmlFor ? (
        <label htmlFor={htmlFor} className="text-sm font-medium">{label}</label>
      ) : (
        <p className="text-sm font-medium">{label}</p>
      )}
      {hint ? <p className="mt-0.5 text-xs text-muted-foreground">{hint}</p> : null}
      <div className="mt-2">{children}</div>
    </div>
  );
}

const CHIP =
  "h-7 rounded-full border px-3 text-xs data-[state=on]:border-primary/50 data-[state=on]:bg-primary/12 data-[state=on]:text-foreground";

export interface RuleFormProps {
  initial: Rule;
  /** The saved flow being edited. */
  base: Flow | null;
  agents: readonly AgentInfo[];
  defaultAgentId: AgentId | null;
  onCancel: () => void;
  /** Saves, and turns it on when asked. Rejects with what went wrong. */
  onSave: (rule: Rule, turnOn: boolean) => Promise<void>;
}

export function RuleForm({ initial, base, agents, defaultAgentId, onCancel, onSave }: RuleFormProps) {
  const { say, playSound } = useFolio();
  const id = useId();
  const [rule, setRule] = useState(initial);
  const [errors, setErrors] = useState<Partial<Record<RuleField | "name" | "all", string>>>({});
  const [saving, setSaving] = useState(false);
  const instructionRef = useRef<HTMLTextAreaElement>(null);
  const isNew = initial.id === "";
  const { when } = rule;

  useNavigationGuard(!sameRule(rule, initial), {
    title: "Sair sem salvar a regra?",
    description: "O que você mudou nela vai se perder.",
  });

  const change = (patch: Partial<Rule>) => {
    setRule((prev) => ({ ...prev, ...patch }));
    setErrors({});
  };

  async function chooseFolder() {
    if (when.kind !== "folder") return;
    playSound("click");
    try {
      const path = await pickOutputFolder(when.path || null, "Escolher a pasta que o Folio vai olhar");
      if (path) change({ when: { kind: "folder", path } });
    } catch (error) {
      say({ tone: "error", text: "Não consegui abrir o seletor de pastas.", detail: String(error) });
    }
  }

  async function save(turnOn: boolean) {
    const missing = missingInRule(rule);
    if (Object.keys(missing).length > 0) {
      setErrors(missing);
      if (missing.instruction && !missing.when) instructionRef.current?.focus();
      return;
    }
    setSaving(true);
    try {
      const problems = (await flowValidate(flowFromRule(rule, base))).map(problemInWords);
      if (problems.length > 0) {
        setErrors(Object.fromEntries(problems.map((p) => [p.field ?? "all", p.text])));
        return;
      }
      await onSave(rule, turnOn);
    } catch (error) {
      const { text, detail } = refusalInWords(error);
      setErrors({ all: text });
      say({ tone: "error", text, detail });
    } finally {
      setSaving(false);
    }
  }

  const defaultName = agents.find((a) => a.id === defaultAgentId)?.name;
  const agentOptions: { value: RuleAgent; label: string; hint?: string }[] = [
    { value: "default", label: AGENT_WORDS.default, hint: defaultName ? `hoje, ${defaultName}` : undefined },
    ...(["claude", "codex", "agy"] as const).map((agent) => {
      const info = agents.find((a) => a.id === agent);
      return { value: agent, label: AGENT_WORDS[agent], hint: info && !canBeDefault(info) ? "não está pronto" : undefined };
    }),
  ];

  return (
    <form
      data-testid="rule-form"
      aria-label={isNew ? "Nova regra" : `Editar ${initial.name}`}
      className="flex flex-col gap-6 rounded-xl border bg-card p-5 sm:p-6"
      onSubmit={(event) => {
        event.preventDefault();
        void save(isNew);
      }}
    >
      <div className="flex flex-wrap items-center gap-x-2 gap-y-2 text-base leading-relaxed">
        <span>Quando</span>
        <SentenceMenu
          label="Quando"
          value={startOf(when)}
          options={(Object.keys(START_WORDS) as StartChoice[]).map((value) => ({ value, label: START_WORDS[value] }))}
          onChange={(choice) => change({ when: whenFor(choice, when) })}
        />
        <span aria-hidden="true" className="text-muted-foreground">→</span>
        <span>{agentPhrase(rule.agent)}</span>
        <SentenceMenu label="Agente" value={rule.agent} options={agentOptions} onChange={(agent) => change({ agent })} />
      </div>

      {when.kind === "event" ? (
        <>
          <Field label="Qual tarefa?" hint="Sem escolher nenhuma, vale para todas.">
            <ToggleGroup
              type="multiple"
              value={when.tools}
              onValueChange={(tools: string[]) => change({ when: { ...when, tools } })}
              spacing={1.5}
              aria-label="Qual tarefa?"
              className="w-full flex-wrap"
            >
              {Object.entries(JOB_WORDS).map(([tool, words]) => (
                <ToggleGroupItem key={tool} value={tool} className={CHIP}>
                  {words.menu}
                </ToggleGroupItem>
              ))}
            </ToggleGroup>
          </Field>
          <Field
            label="Só arquivos com este nome"
            hint="Uma parte do nome já basta. Em branco, vale para todos."
            htmlFor={`${id}-contains`}
          >
            <Input
              id={`${id}-contains`}
              value={when.nameContains}
              maxLength={200}
              placeholder="relatório"
              className="max-w-80"
              onChange={(e) => change({ when: { ...when, nameContains: e.target.value } })}
            />
          </Field>
        </>
      ) : null}
      {when.kind === "folder" ? (
        <Field label="Qual pasta?" hint="Só contam os PDFs que chegarem depois de ligar a regra.">
          <div className="flex min-w-0 items-center gap-3">
            <Button type="button" variant="outline" onClick={() => void chooseFolder()}>
              {when.path ? "Trocar pasta" : "Escolher pasta"}
            </Button>
            {when.path ? (
              <span className="min-w-0 truncate text-sm" title={when.path}>{folderName(when.path)}</span>
            ) : null}
          </div>
        </Field>
      ) : null}
      {when.kind === "daily" ? (
        <Field
          label="A que horas?"
          hint="Se o Folio estiver fechado na hora, ele faz quando você abrir."
          htmlFor={`${id}-at`}
        >
          <Input
            id={`${id}-at`}
            type="time"
            value={when.at}
            className="w-32"
            onChange={(e) => change({ when: { kind: "daily", at: e.target.value } })}
          />
        </Field>
      ) : null}
      {errors.when ? <p role="alert" className="-mt-3 text-sm text-destructive">{errors.when}</p> : null}

      <Field label="O que a IA deve fazer?" htmlFor={`${id}-instruction`}>
        <textarea
          ref={instructionRef}
          id={`${id}-instruction`}
          rows={4}
          value={rule.instruction}
          maxLength={9_000}
          aria-invalid={Boolean(errors.instruction)}
          aria-describedby={errors.instruction ? `${id}-instruction-error` : undefined}
          placeholder="Resuma cada nota em cinco tópicos e guarde em uma nota nova."
          onChange={(e) => change({ instruction: e.target.value })}
          className="field-sizing-content max-h-80 min-h-24 w-full resize-y rounded-lg border border-input bg-transparent px-3 py-2 text-sm leading-relaxed outline-none placeholder:text-muted-foreground focus-visible:border-ring focus-visible:ring-3 focus-visible:ring-ring/50 aria-invalid:border-destructive dark:bg-input/30"
        />
        {errors.instruction ? (
          <p id={`${id}-instruction-error`} role="alert" className="mt-1.5 text-sm text-destructive">
            {errors.instruction}
          </p>
        ) : null}
      </Field>

      {when.kind !== "daily" ? (
        <Field label="Se vierem vários arquivos de uma vez">
          <ToggleGroup
            type="single"
            value={rule.mode}
            onValueChange={(mode) => mode && change({ mode: mode as Rule["mode"] })}
            spacing={1}
            aria-label="Se vierem vários arquivos de uma vez"
            className="flex-wrap rounded-lg border bg-muted/60 p-0.5"
          >
            {([["all", "Um pedido com todos"], ["each", "Um pedido para cada"]] as const).map(([value, label]) => (
              <ToggleGroupItem
                key={value}
                value={value}
                className="px-3 text-muted-foreground hover:bg-transparent data-[state=on]:bg-background data-[state=on]:text-foreground data-[state=on]:shadow-xs"
              >
                {label}
              </ToggleGroupItem>
            ))}
          </ToggleGroup>
        </Field>
      ) : null}

      <Field label="Nome da regra" htmlFor={`${id}-name`}>
        <Input
          id={`${id}-name`}
          value={rule.name}
          maxLength={100}
          placeholder={suggestedName(rule)}
          aria-invalid={Boolean(errors.name)}
          className="max-w-96"
          onChange={(e) => change({ name: e.target.value })}
        />
        {errors.name ? <p role="alert" className="mt-1.5 text-sm text-destructive">{errors.name}</p> : null}
      </Field>

      {errors.all ? <p role="alert" className="text-sm text-destructive">{errors.all}</p> : null}
      <div className="flex flex-wrap items-center gap-2 border-t pt-4">
        <Button type="submit" disabled={saving}>
          {saving ? "Salvando…" : isNew ? "Criar e ligar" : "Salvar"}
        </Button>
        {isNew ? (
          <Button type="button" variant="outline" disabled={saving} onClick={() => void save(false)}>
            Criar desligada
          </Button>
        ) : null}
        <Button type="button" variant="ghost" disabled={saving} onClick={onCancel}>
          Cancelar
        </Button>
      </div>
    </form>
  );
}
