import { useState } from "react";
import { FileText, FolderOpen, NotebookText, Type } from "lucide-react";

import { revealFile } from "@/api";
import { Button } from "@/components/ui/button";
import { basenameOfPath, documentKindForPath } from "@/folio/chat-logic";
import { usePanel } from "@/panel/panel";
import { count, useFlows } from "../flows";
import { runErrorText } from "../run-errors";
import { changedSince, isActive, relativeTime, type RunView } from "../runs";
import type { FlowNode, ItemSummary } from "../types";
import { ORIGIN_WORDS, outputLabel, RUN_STATUS_WORDS } from "../wording";
import { useEditor } from "./context";
import { StepStatusMark } from "./StepNode";
import { PauseForm } from "../PauseForm";

const FIRST = 8;
const ICON = { pdf: FileText, note: NotebookText, text: Type };

function Items({ title, items, live }: { title: string; items: ItemSummary[]; live: boolean }) {
  const { openDocument } = usePanel();
  const [all, setAll] = useState(false);
  return (
    <section>
      <h3 className="mb-1.5 text-xs font-medium text-muted-foreground">{`${title} (${items.length})`}</h3>
      <ul className="flex flex-col gap-1">
        {(all ? items : items.slice(0, FIRST)).map((item, i) => {
          const Icon = ICON[item.kind];
          const kind = item.file ? documentKindForPath(item.file) : null;
          return (
            <li key={i} className="rounded-lg bg-muted/60 px-2.5 py-1.5">
              <div className="flex items-center gap-2 text-sm">
                <Icon className="size-3.5 shrink-0 text-muted-foreground" aria-hidden="true" />
                <span className="min-w-0 flex-1 truncate" title={item.name}>{item.kind === "text" ? "Texto" : item.name}</span>
                {kind && !live ? (
                  <Button size="xs" variant="ghost" aria-label={`Ver ${item.name}`} onClick={() => openDocument({ kind, path: item.file! })}>
                    Ver
                  </Button>
                ) : null}
              </div>
              {item.textPreview ? <p className="mt-1 line-clamp-4 text-xs break-words text-muted-foreground">{item.textPreview}</p> : null}
            </li>
          );
        })}
      </ul>
      {items.length === 0 ? <p className="text-sm text-muted-foreground">Nada</p> : null}
      {items.length > FIRST && !all ? (
        <Button size="xs" variant="ghost" className="mt-1" onClick={() => setAll(true)}>
          {`Mostrar os outros ${items.length - FIRST}`}
        </Button>
      ) : null}
    </section>
  );
}

function Problem({ raw }: { raw: string }) {
  const { text, detail } = runErrorText(raw);
  return (
    <div className="rounded-lg border border-destructive/40 bg-destructive/[0.07] px-3 py-2 text-sm">
      <p className="text-pretty">{text}</p>
      {detail ? <p className="mt-1 text-xs break-words text-muted-foreground">{detail}</p> : null}
    </div>
  );
}

/** What went in and out of one step in the run on screen. */
export function StepRunDetails({ node, view }: { node: FlowNode; view: RunView }) {
  const { waiting, catalogue } = useEditor();
  const step = view.record.steps[node.id];
  const asks = waiting.get(node.id);
  const answer = view.record.answers?.[node.id]?.text ?? step?.responsePreview;
  const live = isActive(view.record.status);
  if (!step) {
    return <p className="text-sm text-muted-foreground">{live ? "Este passo ainda não começou." : "Este passo não estava nesta rodada."}</p>;
  }
  const start = catalogue.get(node.kind)?.group === "trigger";
  const ports = Object.entries(step.outputs);
  return (
    <div className="flex flex-col gap-4">
      <div>
        <StepStatusMark status={step.status} progress={view.progress[node.id]} />
      </div>
      {asks ? <PauseForm request={asks.request} /> : null}
      {step.error ? <Problem raw={step.error} /> : null}
      {step.errorCount > 0 ? <p className="text-sm">{count(step.errorCount, "arquivo deu erro", "arquivos deram erro")}.</p> : null}
      {step.status === "skipped" ? <p className="text-sm text-muted-foreground">Nada chegou aqui desta vez.</p> : null}
      {answer ? (
        <section>
          <h3 className="mb-1.5 text-xs font-medium text-muted-foreground">Resposta da IA</h3>
          <p className="max-h-72 overflow-y-auto rounded-lg bg-muted/60 px-3 py-2 text-sm break-words whitespace-pre-wrap">{answer}</p>
        </section>
      ) : null}
      {!start && step.inputs.length > 0 ? <Items title="O que entrou" items={step.inputs} live={live} /> : null}
      {ports.map(([port, items]) =>
        ports.length > 1 && items.length === 0 ? null : (
          <Items
            key={port}
            title={ports.length > 1 ? `Saiu por “${outputLabel(node, { id: port, isError: port === "error", label: choiceLabel(node, port) })}”` : "O que saiu"}
            items={items}
            live={live}
          />
        ),
      )}
    </div>
  );
}

function choiceLabel(node: FlowNode, port: string): string | undefined {
  const choices = node.params.choices;
  if (!Array.isArray(choices)) return undefined;
  return choices.find((c: { id?: string; label?: string } | null) => c?.id === port)?.label;
}

export function RunSummary({ view, testFolder }: { view: RunView; testFolder: string | null }) {
  const { flow } = useEditor();
  const { withClient } = useFlows();
  const { openDocument } = usePanel();
  const { record, test, queued } = view;
  const live = queued || isActive(record.status);
  return (
    <div className="flex flex-col gap-4">
      <div className="text-sm">
        <p className="font-medium">{queued ? "Na fila" : RUN_STATUS_WORDS[record.status]}</p>
        <p className="text-muted-foreground">
          {test ? "Teste, " : `Começou ${ORIGIN_WORDS[record.origin] ?? ""} `}
          {relativeTime(record.startedAtMs)}
        </p>
      </div>
      {record.error ? <Problem raw={record.error} /> : null}
      {changedSince(record, flow.nodes.map((n) => n.id)) ? (
        <p className="text-sm text-muted-foreground">O fluxo mudou depois desta rodada, então alguns passos dela não aparecem.</p>
      ) : null}
      <p className="text-sm text-muted-foreground">Clique em um passo para ver o que entrou e o que saiu.</p>
      {testFolder && !live ? (
        <Button variant="outline" size="sm" className="self-start" onClick={() => void withClient((c) => c.openTestFolder(testFolder)).catch(() => {})}>
          <FolderOpen data-icon="inline-start" /> Abrir a pasta do teste
        </Button>
      ) : null}
      {record.savedFiles.length > 0 ? (
        <section>
          <h3 className="mb-1.5 text-xs font-medium text-muted-foreground">{count(record.savedFiles.length, "arquivo salvo", "arquivos salvos")}</h3>
          <ul className="flex flex-col gap-1">
            {record.savedFiles.map((file) => {
              const kind = documentKindForPath(file);
              return (
                <li key={file} className="flex items-center gap-1 rounded-lg bg-muted/60 py-1 pr-1 pl-2.5 text-sm">
                  <span className="min-w-0 flex-1 truncate" title={file}>{basenameOfPath(file)}</span>
                  {kind ? (
                    <Button size="xs" variant="ghost" onClick={() => openDocument({ kind, path: file })} aria-label={`Ver ${basenameOfPath(file)}`}>
                      Ver
                    </Button>
                  ) : null}
                  <Button size="icon-xs" variant="ghost" title="Mostrar na pasta" aria-label={`Mostrar ${basenameOfPath(file)} na pasta`} onClick={() => void revealFile(file).catch(() => {})}>
                    <FolderOpen />
                  </Button>
                </li>
              );
            })}
          </ul>
        </section>
      ) : null}
    </div>
  );
}
