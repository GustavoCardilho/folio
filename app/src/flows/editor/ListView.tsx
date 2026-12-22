import { useId, useMemo } from "react";
import { ChevronDown, CircleAlert, Plus, X } from "lucide-react";

import { Button } from "@/components/ui/button";
import { cn } from "@/lib/utils";
import { disconnect, isTrigger, outputPorts, readingOrder, refuseConnection, type Port } from "../graph";
import { groupHue, stepIcon } from "../look";
import { PauseForm } from "../PauseForm";
import { TemplateText } from "../TemplateText";
import type { FlowNode } from "../types";
import { outputLabel, problemLine, stepTitle, stepWords } from "../wording";
import { besideElement, useEditor } from "./context";
import { StepSettings } from "./Inspector";
import { StepRunDetails } from "./RunDetails";
import { StepStatusMark } from "./StepNode";

const LINK =
  "rounded-sm font-medium underline decoration-primary/50 underline-offset-3 outline-none hover:decoration-primary focus-visible:ring-3 focus-visible:ring-ring/50";

/**
 * The same flow as a numbered list. It does all the drawing does with plain
 * buttons and menus, so it is the way in for keyboards, screen readers and
 * narrow windows.
 */
export function ListView({ inline }: { inline: boolean }) {
  const { catalogue, flow, selected, select } = useEditor();
  const order = useMemo(() => readingOrder(catalogue, flow), [catalogue, flow]);
  const number = useMemo(() => new Map(order.map((n, i) => [n.id, i + 1])), [order]);
  const base = useId();
  const goTo = (id: string) => {
    select([id]);
    document.getElementById(`${base}-${id}`)?.focus();
  };
  return (
    <div className="h-full min-w-0 flex-1 overflow-y-auto" data-testid="flow-list">
      <ol className="mx-auto flex w-full max-w-2xl flex-col gap-3 px-4 pt-4 pb-28 sm:px-6" aria-label="Passos do fluxo, na ordem em que acontecem">
        {order.map((node) => (
          <Step
            key={node.id}
            node={node}
            number={number}
            buttonId={`${base}-${node.id}`}
            open={selected.has(node.id)}
            inline={inline}
            goTo={goTo}
          />
        ))}
      </ol>
    </div>
  );
}

function Step({
  node,
  number,
  buttonId,
  open,
  inline,
  goTo,
}: {
  node: FlowNode;
  number: ReadonlyMap<string, number>;
  buttonId: string;
  open: boolean;
  inline: boolean;
  goTo: (id: string) => void;
}) {
  const { catalogue, flow, kinds, problems, run, waiting, select, stepTitle: titleOf } = useEditor();
  const spec = catalogue.get(node.kind);
  const Icon = stepIcon(node.kind);
  const wrong = run ? [] : (problems.get(node.id) ?? []);
  const step = run?.record.steps[node.id];
  const ports = outputPorts(catalogue, node, kinds.get(node.id));
  const before = flow.edges.filter((e) => e.to === node.id);
  const asks = waiting.get(node.id);
  const bodyId = `${buttonId}-body`;
  const name = (id: string) => `${number.get(id) ?? "?"}. ${titleOf(id) ?? ""}`;
  return (
    <li
      data-testid={`flow-item-${node.id}`}
      className={cn("rounded-2xl border bg-card shadow-xs", groupHue(spec?.group), wrong.length > 0 && "border-warning", open && "border-primary/60")}
    >
      <h3>
        <button
          type="button"
          id={buttonId}
          aria-expanded={inline ? open : undefined}
          aria-pressed={inline ? undefined : open}
          aria-controls={inline && open ? bodyId : undefined}
          onClick={() => select(open ? [] : [node.id])}
          className="flex w-full items-start gap-3 rounded-2xl p-3.5 text-left outline-none focus-visible:ring-3 focus-visible:ring-ring/50"
        >
          <span className="flow-tint grid size-8 shrink-0 place-items-center rounded-lg">
            <Icon className="size-4.5" aria-hidden="true" />
          </span>
          <span className="min-w-0 flex-1">
            <span className="flex items-center gap-2">
              <span className="min-w-0 truncate text-sm font-semibold">{`${number.get(node.id)}. ${stepTitle(node)}`}</span>
              {step ? <StepStatusMark status={step.status} progress={run?.progress[node.id]} /> : null}
            </span>
            <span className="block text-sm font-normal text-pretty text-muted-foreground">
              <TemplateText text={stepWords(node.kind).sentence(node.params)} stepTitle={titleOf} />
            </span>
            {wrong.map((p, i) => (
              <span key={i} className="mt-1 flex items-start gap-1.5 text-sm font-normal">
                <CircleAlert className="mt-0.5 size-3.5 shrink-0 text-warning" aria-hidden="true" />
                {problemLine(p, node.kind)}
              </span>
            ))}
          </span>
          {inline ? <ChevronDown className={cn("mt-1 size-4 shrink-0 text-muted-foreground transition-transform", open && "rotate-180")} aria-hidden="true" /> : null}
        </button>
      </h3>
      {asks && !(inline && open) ? (
        <div className="mx-3.5 mb-3.5 rounded-xl border border-warning/50 bg-warning/[0.07] p-3.5">
          <PauseForm request={asks.request} />
        </div>
      ) : null}
      {inline && open ? (
        <div id={bodyId} className="border-t px-4 py-4">
          {run ? <StepRunDetails node={node} view={run} /> : <StepSettings node={node} />}
        </div>
      ) : null}
      <div className="border-t px-3.5 py-2.5 text-xs">
        {before.length > 0 ? (
          <p className="mb-1.5 text-muted-foreground">
            Vem depois de{" "}
            {before.map((e, i) => {
              const from = flow.nodes.find((n) => n.id === e.from);
              const fromPorts = from ? outputPorts(catalogue, from, kinds.get(from.id)) : [];
              const port = fromPorts.find((p) => p.id === e.output);
              return (
                <span key={`${e.from}:${e.output}`}>
                  {i > 0 ? ", " : ""}
                  <button type="button" className={LINK} onClick={() => goTo(e.from)}>
                    {name(e.from)}
                  </button>
                  {from && port && fromPorts.length > 1 ? ` (${outputLabel(from, port)})` : ""}
                </span>
              );
            })}
          </p>
        ) : null}
        <ul className="flex flex-col gap-1.5">
          {ports.map((port) => (
            <Way key={port.id} node={node} port={port} many={ports.length > 1} name={name} goTo={goTo} />
          ))}
        </ul>
      </div>
    </li>
  );
}

/** One way out: where it leads, and how to change that. */
function Way({
  node,
  port,
  many,
  name,
  goTo,
}: {
  node: FlowNode;
  port: Port;
  many: boolean;
  name: (id: string) => string;
  goTo: (id: string) => void;
}) {
  const { catalogue, flow, run, edit, openAdd, connect } = useEditor();
  const label = outputLabel(node, port);
  const lines = flow.edges.filter((e) => e.from === node.id && e.output === port.id);
  const others = run
    ? []
    : flow.nodes.filter(
        (n) =>
          !isTrigger(catalogue, n) &&
          refuseConnection(catalogue, flow, { from: node.id, output: port.id, to: n.id }) === null,
      );
  const from = many ? `${name(node.id)}, em “${label}”` : name(node.id);
  return (
    <li className="flex flex-wrap items-center gap-x-1.5 gap-y-1">
      <span className={cn("text-muted-foreground", port.isError && "text-destructive")}>{many ? `${label}:` : "Depois:"}</span>
      {lines.length === 0 ? <span className="text-muted-foreground">termina aqui</span> : null}
      {lines.map((edge) => {
        const passed = run?.record.steps[node.id]?.outputs[port.id]?.length;
        return (
          <span key={edge.to} className="inline-flex items-center gap-0.5">
            <button type="button" className={LINK} onClick={() => goTo(edge.to)}>
              {name(edge.to)}
            </button>
            {passed ? <span className="text-muted-foreground">{` (${passed} ${passed === 1 ? "item" : "itens"})`}</span> : null}
            {run ? null : (
              <>
                <Button
                  size="icon-xs"
                  variant="ghost"
                  aria-label={`Adicionar passo entre ${name(node.id)} e ${name(edge.to)}`}
                  title="Adicionar passo no meio"
                  onClick={(e) => openAdd({ from: node.id, output: port.id, before: edge.to, at: besideElement(e.currentTarget) })}
                >
                  <Plus />
                </Button>
                <Button
                  size="icon-xs"
                  variant="ghost"
                  aria-label={`Desligar ${name(node.id)} de ${name(edge.to)}`}
                  title="Desfazer a ligação"
                  onClick={() => edit((f) => disconnect(f, [edge]))}
                >
                  <X />
                </Button>
              </>
            )}
          </span>
        );
      })}
      {run ? null : (
        <span className="ml-auto flex items-center gap-1.5">
          {others.length > 0 ? (
            <select
              aria-label={`Ligar ${from} a um passo que já existe`}
              value=""
              onChange={(e) => e.currentTarget.value && connect({ from: node.id, output: port.id, to: e.currentTarget.value })}
              className="h-6 max-w-32 rounded-md border bg-background px-1 text-xs outline-none focus-visible:ring-3 focus-visible:ring-ring/50 dark:bg-popover"
            >
              <option value="">Ligar a…</option>
              {others.map((n) => (
                <option key={n.id} value={n.id}>
                  {name(n.id)}
                </option>
              ))}
            </select>
          ) : null}
          <Button
            size="xs"
            variant="outline"
            aria-label={`Adicionar passo depois de ${from}`}
            data-testid={`flow-list-add-${node.id}-${port.id}`}
            onClick={(e) => openAdd({ from: node.id, output: port.id, at: besideElement(e.currentTarget) })}
          >
            <Plus data-icon="inline-start" />
            Adicionar passo
          </Button>
        </span>
      )}
    </li>
  );
}
