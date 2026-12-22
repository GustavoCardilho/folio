import "./flows.css";

import { useId, useRef, useState } from "react";
import { useIsPresent } from "motion/react";
import { CircleAlert, Copy, Ellipsis, Pencil, Play, Plus, Sparkles, Trash2 } from "lucide-react";

import { flowView, useNavigation } from "@/app/navigation";
import { Button } from "@/components/ui/button";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuTrigger,
} from "@/components/ui/dropdown-menu";
import { Skeleton } from "@/components/ui/skeleton";
import { Switch } from "@/components/ui/switch";
import { useAskFolio } from "@/folio/chat";
import { cn } from "@/lib/utils";
import { PageLayout, PageSection } from "@/pages/PageLayout";
import { count, useFlows, useRuns } from "./flows";
import { emptyFlow, type Catalogue } from "./graph";
import { Miniature } from "./Miniature";
import { PauseForm } from "./PauseForm";
import { RunDialog } from "./RunDialog";
import { isActive, relativeTime, runProgress } from "./runs";
import { TemplateText } from "./TemplateText";
import type { FlowDetails, FlowTemplate } from "./types";
import { RUN_STATUS_WORDS, stepTitle, stepWords, TEMPLATE_WORDS } from "./wording";

const EXAMPLES = [
  "Resumir cada PDF que chegar em Downloads",
  "Pôr marca d'água e senha nos PDFs que eu escolher",
  "Separar contratos de notas fiscais em pastas",
];

/** The request goes to the chat as a draft: the user reads it and sends it. */
function DescribeIt() {
  const askFolio = useAskFolio();
  const [wish, setWish] = useState("");
  const id = useId();
  const ask = () => {
    const text = wish.trim();
    if (!text) return;
    askFolio("", `Monte um fluxo no Folio para mim: ${text}`);
    setWish("");
  };
  return (
    <form
      className="rounded-2xl border bg-card p-4 shadow-xs"
      onSubmit={(event) => {
        event.preventDefault();
        ask();
      }}
    >
      <label htmlFor={id} className="flex items-center gap-2 text-sm font-medium">
        <Sparkles className="size-4 text-primary" aria-hidden="true" />
        Descreva o que você quer
      </label>
      <div className="mt-2.5 flex flex-col gap-2 sm:flex-row">
        <textarea
          id={id}
          rows={2}
          value={wish}
          onChange={(e) => setWish(e.currentTarget.value)}
          onKeyDown={(e) => {
            if (e.key !== "Enter" || e.shiftKey || e.nativeEvent.isComposing) return;
            e.preventDefault();
            ask();
          }}
          placeholder="Quando chegar um PDF, resuma e guarde o resumo na pasta Leituras"
          className="min-h-16 flex-1 resize-none rounded-lg border border-input bg-transparent px-3 py-2 text-sm outline-none placeholder:text-muted-foreground focus-visible:border-ring focus-visible:ring-3 focus-visible:ring-ring/50 dark:bg-input/30"
        />
        <Button type="submit" size="lg" disabled={!wish.trim()} className="self-end">
          Pedir ao Folio
        </Button>
      </div>
      <div className="mt-2.5 flex flex-wrap items-center gap-1.5">
        <span className="text-xs text-muted-foreground">Por exemplo:</span>
        {EXAMPLES.map((example) => (
          <button
            key={example}
            type="button"
            onClick={() => setWish(example)}
            className="rounded-full border px-2.5 py-1 text-xs transition-colors outline-none hover:bg-muted focus-visible:ring-3 focus-visible:ring-ring/50"
          >
            {example}
          </button>
        ))}
      </div>
    </form>
  );
}

function Waiting() {
  const { waiting } = useRuns();
  const { flows } = useFlows();
  if (waiting.length === 0) return null;
  return (
    <PageSection title="Esperando você" description="Estes fluxos pararam e continuam com a sua resposta.">
      <ul className="grid gap-3 sm:grid-cols-2">
        {waiting.map(({ request, flowId, flowName, test }) => {
          const step = flows?.find((f) => f.flow.id === flowId)?.flow.nodes.find((n) => n.id === request.node_id);
          return (
            <li key={request.pause_id} className="rounded-2xl border border-warning/50 bg-warning/[0.07] p-4">
              <p className="mb-2 truncate text-xs text-muted-foreground">
                {flowName}
                {step ? ` · ${stepTitle(step)}` : ""}
                {test ? " (teste)" : ""}
              </p>
              <PauseForm request={request} />
            </li>
          );
        })}
      </ul>
    </PageSection>
  );
}

function LastResult({ details }: { details: FlowDetails }) {
  const { runs } = useRuns();
  const { flow, problems, lastRun } = details;
  const active = Object.values(runs).find((r) => r.record.flowId === flow.id && (r.queued || isActive(r.record.status)));
  if (active) {
    const { done, total } = runProgress(active.record, flow.nodes.map((n) => n.id));
    const paused = active.record.status === "paused";
    return (
      <span className={cn("flex items-center gap-1.5", paused ? "text-foreground" : "text-primary")}>
        <span className="flow-pulse size-2 rounded-full bg-primary" aria-hidden="true" />
        {active.queued ? "Na fila" : paused ? "Esperando você" : `Rodando: ${done} de ${total}`}
      </span>
    );
  }
  if (problems.length > 0) {
    return (
      <span className="flex items-center gap-1.5 text-foreground">
        <CircleAlert className="size-3.5 text-warning" aria-hidden="true" />
        {count(problems.length, "coisa para arrumar", "coisas para arrumar")}
      </span>
    );
  }
  if (!lastRun) return <span>Ainda não rodou</span>;
  const good = lastRun.status === "succeeded";
  return (
    <span className="flex min-w-0 items-center gap-1.5" title={lastRun.error ?? undefined}>
      <span
        className={cn("size-2 shrink-0 rounded-full", good ? "bg-success" : lastRun.status === "cancelled" ? "bg-muted-foreground/50" : "bg-destructive")}
        aria-hidden="true"
      />
      <span className="truncate">
        {RUN_STATUS_WORDS[lastRun.status]} {relativeTime(lastRun.startedAtMs)}
      </span>
    </span>
  );
}

function FlowCard({ details, catalogue }: { details: FlowDetails; catalogue: Catalogue }) {
  const { navigate } = useNavigation();
  const { setEnabled, run, create, remove } = useFlows();
  const [asking, setAsking] = useState<"run" | "remove" | null>(null);
  const [busy, setBusy] = useState(false);
  const { flow, problems } = details;
  const start = flow.nodes.find((n) => catalogue.get(n.kind)?.group === "trigger");
  const manual = start?.kind === "trigger.manual";
  const open = () => navigate(flowView(flow.id));

  const toggle = async (enabled: boolean) => {
    if (enabled && problems.length > 0) return open();
    setBusy(true);
    await setEnabled(flow.id, enabled);
    setBusy(false);
  };

  return (
    <li className="relative flex flex-col overflow-hidden rounded-2xl border bg-card shadow-xs transition-shadow focus-within:shadow-md hover:shadow-md">
      <div className="border-b bg-muted/40 px-3 py-2">
        <Miniature flow={flow} catalogue={catalogue} />
      </div>
      <div className="flex flex-1 flex-col gap-1 p-4 pb-3">
        <h3 className="font-medium text-pretty">
          <button
            type="button"
            onClick={open}
            className="text-left outline-none after:absolute after:inset-0 after:rounded-2xl focus-visible:after:ring-3 focus-visible:after:ring-ring/50"
          >
            {flow.name}
          </button>
        </h3>
        <p className="line-clamp-2 text-sm text-muted-foreground">
          {start ? <TemplateText text={stepWords(start.kind).sentence(start.params)} /> : "Falta dizer quando começa"}
          {`, ${count(Math.max(0, flow.nodes.length - (start ? 1 : 0)), "passo", "passos")}`}
        </p>
        <div className="mt-1 text-xs text-muted-foreground">
          <LastResult details={details} />
        </div>
      </div>
      <div className="relative z-10 flex items-center gap-2 border-t px-4 py-2.5">
        <label className="flex items-center gap-2 text-xs text-muted-foreground">
          <Switch
            size="sm"
            checked={flow.enabled}
            disabled={busy}
            onCheckedChange={(on) => void toggle(on)}
            aria-label={`${flow.enabled ? "Desligar" : "Ligar"} ${flow.name}`}
          />
          {flow.enabled ? "Ligado" : "Desligado"}
        </label>
        <span className="flex-1" />
        <Button
          size="sm"
          variant={manual ? "secondary" : "ghost"}
          onClick={() => (problems.length > 0 ? open() : setAsking("run"))}
        >
          <Play data-icon="inline-start" />
          Rodar agora
        </Button>
        <DropdownMenu>
          <DropdownMenuTrigger asChild>
            <Button size="icon-sm" variant="ghost" aria-label={`Mais ações para ${flow.name}`}>
              <Ellipsis />
            </Button>
          </DropdownMenuTrigger>
          <DropdownMenuContent align="end" className="w-40">
            <DropdownMenuItem onSelect={open}>
              <Pencil /> Editar
            </DropdownMenuItem>
            <DropdownMenuItem onSelect={() => void create({ ...flow, name: `${flow.name} (cópia)`, createdBy: "user" })}>
              <Copy /> Duplicar
            </DropdownMenuItem>
            <DropdownMenuItem variant="destructive" onSelect={() => setAsking("remove")}>
              <Trash2 /> Apagar
            </DropdownMenuItem>
          </DropdownMenuContent>
        </DropdownMenu>
      </div>
      {asking === "run" ? (
        <RunDialog
          mode="run"
          flow={flow}
          catalogue={catalogue}
          onClose={() => setAsking(null)}
          onStart={(files) => void run(flow.id, files).then((id) => id && open())}
        />
      ) : null}
      <RemoveDialog
        open={asking === "remove"}
        name={flow.name}
        onClose={() => setAsking(null)}
        onRemove={() => void remove(flow.id)}
      />
    </li>
  );
}

export function RemoveDialog({
  open,
  name,
  onClose,
  onRemove,
}: {
  open: boolean;
  name: string;
  onClose: () => void;
  onRemove: () => void;
}) {
  return (
    <Dialog open={open} onOpenChange={(next) => !next && onClose()}>
      <DialogContent showCloseButton={false}>
        <DialogHeader>
          <DialogTitle>Apagar “{name}”?</DialogTitle>
          <DialogDescription>
            O fluxo e as rodadas dele somem. Os arquivos que ele já fez continuam onde estão.
          </DialogDescription>
        </DialogHeader>
        <DialogFooter>
          <Button variant="outline" onClick={onClose}>
            Manter
          </Button>
          <Button
            variant="destructive"
            onClick={() => {
              onRemove();
              onClose();
            }}
          >
            Apagar
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
}

function TemplateCard({ template, catalogue }: { template: FlowTemplate; catalogue: Catalogue }) {
  const { create } = useFlows();
  const words = TEMPLATE_WORDS[template.slug];
  const title = words?.title ?? template.flow.name;
  return (
    <li>
      <button
        type="button"
        data-testid={`flow-template-${template.slug}`}
        onClick={() => void create(template.flow)}
        className="group flex h-full w-full flex-col rounded-2xl border bg-card p-3 text-left transition-[border-color,box-shadow] outline-none hover:border-primary/40 hover:shadow-sm focus-visible:ring-3 focus-visible:ring-ring/50"
      >
        <Miniature flow={template.flow} catalogue={catalogue} className="mb-2 h-16" />
        <span className="text-sm font-medium">{title}</span>
        {words ? <span className="mt-0.5 text-xs text-pretty text-muted-foreground">{words.text}</span> : null}
        <span className="mt-auto pt-2 text-xs font-medium underline decoration-primary/60 underline-offset-4 group-hover:decoration-primary">
          Usar este
        </span>
      </button>
    </li>
  );
}

export function FlowsPage() {
  const { templates, catalogue, reload, create, ...latest } = useFlows();
  const { waiting: latestWaiting } = useRuns();
  // Sections that come in while the page is leaving would never finish leaving.
  const present = useIsPresent();
  const shown = useRef({ flows: latest.flows, loadError: latest.loadError, waiting: latestWaiting.length > 0 });
  if (present) shown.current = { flows: latest.flows, loadError: latest.loadError, waiting: latestWaiting.length > 0 };
  const { flows, loadError, waiting } = shown.current;
  const none = flows?.length === 0;

  const blank = (
    <Button
      variant="outline"
      disabled={!catalogue}
      onClick={() => catalogue && void create(emptyFlow(catalogue, "", "Meu fluxo"))}
    >
      <Plus data-icon="inline-start" />
      Começar do zero
    </Button>
  );

  const sections = [
    ...(waiting ? [<Waiting key="waiting" />] : []),
    <DescribeIt key="describe" />,
    ...(loadError
      ? [
          <div key="error" role="alert" className="flex flex-wrap items-center gap-3 rounded-2xl border p-4 text-sm">
            <CircleAlert className="size-4 text-destructive" aria-hidden="true" />
            <span className="flex-1">{loadError}</span>
            <Button size="sm" variant="outline" onClick={() => void reload()}>
              Tentar de novo
            </Button>
          </div>,
        ]
      : []),
    ...(none
      ? []
      : [
          <PageSection key="flows" title="Seus fluxos">
            {flows && catalogue ? (
              <ul className="grid gap-4 sm:grid-cols-2" data-testid="flow-cards">
                {flows.map((details) => (
                  <FlowCard key={details.flow.id} details={details} catalogue={catalogue} />
                ))}
              </ul>
            ) : loadError ? null : (
              <div className="grid gap-4 sm:grid-cols-2" aria-busy="true">
                <Skeleton className="h-64 rounded-2xl" />
                <Skeleton className="h-64 rounded-2xl" />
              </div>
            )}
          </PageSection>,
        ]),
    <PageSection
      key="templates"
      title={none ? "Comece por um pronto" : "Fluxos prontos"}
      description={
        none
          ? "Um fluxo faz vários passos por você, um depois do outro. Escolha um exemplo, veja como ele funciona e mude o que quiser."
          : "Abrem já preenchidos e desligados. Mude o que quiser antes de ligar."
      }
    >
      {catalogue ? (
        <ul className="grid gap-3 sm:grid-cols-2 lg:grid-cols-3">
          {templates.map((template) => (
            <TemplateCard key={template.slug} template={template} catalogue={catalogue} />
          ))}
        </ul>
      ) : (
        <span />
      )}
      <div className="mt-4">{blank}</div>
    </PageSection>,
  ];

  return (
    <PageLayout
      icon="🪄"
      title="Fluxos"
      description="Junte passos que o Folio faz sozinho: quando algo acontecer, ele converte, separa, pergunta à IA e guarda."
    >
      {sections}
    </PageLayout>
  );
}
