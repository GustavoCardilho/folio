import { useId, useState, type ReactNode } from "react";
import { ChevronDown, Copy, Trash2, X } from "lucide-react";

import { pickOutputFolder } from "@/api";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Switch } from "@/components/ui/switch";
import { cn } from "@/lib/utils";
import { isTrigger, patchStep, setStart } from "../graph";
import { groupHue, stepIcon } from "../look";
import { TemplateText } from "../TemplateText";
import { DEFAULT_MAX_AI_CALLS, MAX_AI_CALLS_CAP, MAX_RETRIES, type ErrorPolicy, type FlowNode } from "../types";
import { ERROR_POLICY_WORDS, GROUP_WORDS, problemText, stepTitle, stepWords } from "../wording";
import { useEditor } from "./context";
import { Field, NumberInput, ParamField, SELECT_CLASS } from "./fields";

function More({ children, open: initial = false }: { children: ReactNode; open?: boolean }) {
  const [open, setOpen] = useState(initial);
  const id = useId();
  return (
    <div className="border-t pt-3">
      <button
        type="button"
        aria-expanded={open}
        aria-controls={id}
        onClick={() => setOpen(!open)}
        className="flex w-full items-center justify-between rounded-md text-sm font-medium outline-none focus-visible:ring-3 focus-visible:ring-ring/50"
      >
        Mais opções
        <ChevronDown className={cn("size-4 text-muted-foreground transition-transform", open && "rotate-180")} aria-hidden="true" />
      </button>
      {open ? <div id={id} className="mt-3 flex flex-col gap-4">{children}</div> : null}
    </div>
  );
}

/** Everything about one step. The form comes from the catalogue. */
export function StepSettings({ node }: { node: FlowNode }) {
  const { catalogue, edit, problems, removeSteps, duplicateSteps, stepTitle: titleOf } = useEditor();
  const spec = catalogue.get(node.kind);
  const words = stepWords(node.kind);
  const start = isTrigger(catalogue, node);
  const shown = (spec?.params ?? []).filter(
    (p) => !p.visibleWhen || (node.params[p.visibleWhen.param] ?? "") === p.visibleWhen.equals,
  );
  const basic = shown.filter((p) => !words.params[p.name]?.advanced);
  const advanced = shown.filter((p) => words.params[p.name]?.advanced);
  const mine = problems.get(node.id) ?? [];
  const general = mine.filter((p) => !p.field || !shown.some((s) => s.name === p.field));
  return (
    <div className="flex flex-col gap-4">
      {general.map((p, i) => (
        <p key={i} className="rounded-lg border border-warning/50 bg-warning/10 px-3 py-2 text-sm text-pretty">
          {problemText(p.code)}
        </p>
      ))}
      {start ? (
        <Field label="O fluxo começa">
          {({ id }) => (
            <select
              id={id}
              className={SELECT_CLASS}
              value={node.kind}
              onChange={(e) => {
                const next = catalogue.get(e.currentTarget.value);
                if (next) edit((f) => setStart(catalogue, f, next).flow);
              }}
            >
              {[...catalogue.values()]
                .filter((s) => s.group === "trigger")
                .map((s) => (
                  <option key={s.kind} value={s.kind}>
                    {stepWords(s.kind).title}
                  </option>
                ))}
            </select>
          )}
        </Field>
      ) : null}
      {basic.map((param) => (
        <ParamField key={`${node.id}:${node.kind}:${param.name}`} node={node} spec={param} />
      ))}
      {spec?.requiresPassword ? (
        <p className="text-sm text-pretty text-muted-foreground">
          O fluxo para aqui e pede a senha, uma vez por rodada. Ela não fica guardada.
        </p>
      ) : null}
      {spec && basic.length === 0 && !spec.requiresPassword && !start ? (
        <p className="text-sm text-muted-foreground">Este passo não tem nada para ajustar.</p>
      ) : null}

      {spec ? (
        <More key={node.id} open={mine.some((p) => advanced.some((a) => a.name === p.field))}>
          {advanced.map((param) => (
            <ParamField key={param.name} node={node} spec={param} />
          ))}
          <Field label="Nome do passo">
            {({ id }) => (
              <Input
                id={id}
                value={node.name ?? ""}
                placeholder={words.title}
                maxLength={80}
                onChange={(e) => {
                  const name = e.currentTarget.value;
                  edit((f) => patchStep(f, node.id, { name }), `${node.id}#name`);
                }}
              />
            )}
          </Field>
          {start ? null : (
            <>
              <Field label="Se der erro" hint={ERROR_POLICY_WORDS[node.onError].hint}>
                {({ id, describedBy }) => (
                  <select
                    id={id}
                    aria-describedby={describedBy}
                    className={SELECT_CLASS}
                    value={node.onError}
                    onChange={(e) => {
                      const onError = e.currentTarget.value as ErrorPolicy;
                      edit((f) => patchStep(f, node.id, { onError }));
                    }}
                  >
                    {Object.entries(ERROR_POLICY_WORDS).map(([value, w]) => (
                      <option key={value} value={value}>{w.label}</option>
                    ))}
                  </select>
                )}
              </Field>
              <Field label="Tentar de novo" hint="Só quando a IA falha ou um arquivo está ocupado.">
                {({ id, describedBy }) => (
                  <select
                    id={id}
                    aria-describedby={describedBy}
                    className={SELECT_CLASS}
                    value={node.retries}
                    onChange={(e) => {
                      const retries = Number(e.currentTarget.value);
                      edit((f) => patchStep(f, node.id, { retries }));
                    }}
                  >
                    {Array.from({ length: MAX_RETRIES + 1 }, (_, n) => (
                      <option key={n} value={n}>{n === 0 ? "Não tentar" : n === 1 ? "Mais uma vez" : `Mais ${n} vezes`}</option>
                    ))}
                  </select>
                )}
              </Field>
              <Field label="Guardar também este resultado" hint="Normalmente só o fim do fluxo é guardado." inline>
                {({ id }) => (
                  <Switch id={id} checked={node.keep} onCheckedChange={(keep) => edit((f) => patchStep(f, node.id, { keep }))} />
                )}
              </Field>
            </>
          )}
        </More>
      ) : null}
      {start && spec ? null : (
        <div className="flex gap-2 border-t pt-3">
          {spec ? (
            <Button variant="ghost" size="sm" onClick={() => duplicateSteps([node.id])}>
              <Copy data-icon="inline-start" /> Duplicar
            </Button>
          ) : null}
          <Button variant="ghost" size="sm" className="text-destructive" aria-label={`Apagar ${titleOf(node.id) ?? "passo"}`} onClick={() => removeSteps([node.id])}>
            <Trash2 data-icon="inline-start" /> Apagar
          </Button>
        </div>
      )}
    </div>
  );
}

export function FlowSettings({ flowProblems }: { flowProblems: string[] }) {
  const { flow, edit, catalogue } = useEditor();
  const usesAi = flow.nodes.some((n) => catalogue.get(n.kind)?.isAi);
  return (
    <div className="flex flex-col gap-4">
      {flowProblems.map((text) => (
        <p key={text} className="rounded-lg border border-warning/50 bg-warning/10 px-3 py-2 text-sm">{text}</p>
      ))}
      <p className="text-sm text-pretty text-muted-foreground">
        Clique em um passo para ajustar. O <strong className="font-medium text-foreground">+</strong> ao lado dele mostra o que pode vir depois.
      </p>
      <Field label="Pasta de resultados" hint="Em branco, usa a sua pasta de notas. Nada é substituído: nomes repetidos ganham um número.">
        {({ id, describedBy }) => (
          <div className="flex gap-1.5">
            <Input
              id={id}
              aria-describedby={describedBy}
              value={flow.outputFolder ?? ""}
              placeholder="Sua pasta de notas"
              onChange={(e) => {
                const outputFolder = e.currentTarget.value || undefined;
                edit((f) => ({ ...f, outputFolder }), "#folder");
              }}
            />
            <Button
              variant="outline"
              onClick={() =>
                void pickOutputFolder(flow.outputFolder ?? null, "Escolher a pasta de resultados")
                  .then((outputFolder) => outputFolder && edit((f) => ({ ...f, outputFolder })))
                  .catch(() => {})
              }
            >
              Escolher
            </Button>
          </div>
        )}
      </Field>
      {usesAi ? (
        <Field label="Limite de pedidos à IA" hint="Em cada rodada. Passando disso, o fluxo para e avisa.">
          {({ id, describedBy }) => (
            <NumberInput
              id={id}
              aria-describedby={describedBy}
              className="w-28"
              integer
              min={1}
              max={MAX_AI_CALLS_CAP}
              value={flow.maxAiCalls ?? DEFAULT_MAX_AI_CALLS}
              onChange={(n) => edit((f) => ({ ...f, maxAiCalls: n ?? undefined }), "#calls")}
            />
          )}
        </Field>
      ) : null}
    </div>
  );
}

function ManySettings({ ids }: { ids: string[] }) {
  const { removeSteps, duplicateSteps } = useEditor();
  return (
    <div className="flex flex-col gap-3">
      <p className="text-sm text-muted-foreground">Mova, copie ou apague todos de uma vez.</p>
      <div className="flex gap-2">
        <Button variant="outline" size="sm" onClick={() => duplicateSteps(ids)}>
          <Copy data-icon="inline-start" /> Duplicar
        </Button>
        <Button variant="destructive" size="sm" onClick={() => removeSteps(ids)}>
          <Trash2 data-icon="inline-start" /> Apagar
        </Button>
      </div>
    </div>
  );
}

/** The column at the right: the chosen step, or the flow when there is none. */
export function Inspector({ flowProblems, children }: { flowProblems: string[]; children?: ReactNode }) {
  const { flow, catalogue, selected, select, run, stepTitle: titleOf } = useEditor();
  const ids = [...selected].filter((id) => flow.nodes.some((n) => n.id === id));
  const node = ids.length === 1 ? flow.nodes.find((n) => n.id === ids[0]) : undefined;
  const spec = node && catalogue.get(node.kind);
  const Icon = node ? stepIcon(node.kind) : null;
  return (
    <aside aria-label={node ? `Ajustes de ${stepTitle(node)}` : run ? "Esta rodada" : "Ajustes do fluxo"} className="flex h-full w-80 shrink-0 flex-col border-l bg-background">
      <div className={cn("flex items-start gap-2.5 border-b px-4 py-3", groupHue(spec?.group))}>
        {Icon ? (
          <span className="flow-tint grid size-8 shrink-0 place-items-center rounded-lg">
            <Icon className="size-4.5" aria-hidden="true" />
          </span>
        ) : null}
        <div className="min-w-0 flex-1">
          <h2 className="truncate text-sm font-semibold">
            {node ? stepTitle(node) : ids.length > 1 ? `${ids.length} passos escolhidos` : run ? "Esta rodada" : "Este fluxo"}
          </h2>
          {node ? (
            <p className="text-xs text-pretty text-muted-foreground">
              {spec ? `${GROUP_WORDS[spec.group].title} · ` : ""}
              <TemplateText text={stepWords(node.kind).sentence(node.params)} stepTitle={titleOf} />
            </p>
          ) : null}
        </div>
        {ids.length > 0 ? (
          <Button variant="ghost" size="icon-sm" aria-label="Fechar ajustes do passo" onClick={() => select([])}>
            <X />
          </Button>
        ) : null}
      </div>
      {/* The end stays clear of the mascot. */}
      <div className="min-h-0 flex-1 overflow-y-auto px-4 pt-4 pb-24">
        {children ??
          (node ? <StepSettings node={node} /> : ids.length > 1 ? <ManySettings ids={ids} /> : <FlowSettings flowProblems={flowProblems} />)}
      </div>
    </aside>
  );
}
