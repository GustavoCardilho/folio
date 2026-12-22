import { useEffect, useState } from "react";
import { CircleAlert, CircleCheck, CircleMinus, FileText, LoaderCircle } from "lucide-react";

import { Button } from "@/components/ui/button";
import { useChatActions } from "@/folio/chat";
import { ChatMarkdown } from "@/folio/ChatMarkdown";
import { useFolio } from "@/folio/folio";
import { flowRuns } from "@/flows/api";
import { usePanel } from "@/panel/panel";
import type { Rule } from "./rules";
import { filesInWords, formatWhen, refusalInWords, summarizeRun, type RunSummary, type RunTone } from "./runs";

const TONE_ICON: Record<RunTone, typeof CircleCheck> = {
  working: LoaderCircle,
  success: CircleCheck,
  error: CircleAlert,
  quiet: CircleMinus,
};
const TONE_CLASS: Record<RunTone, string> = {
  working: "animate-spin text-primary motion-reduce:animate-none",
  success: "text-success",
  error: "text-destructive",
  quiet: "text-muted-foreground",
};
const SHOWN_AT_FIRST = 5;
/** An answer longer than this starts folded. */
const LONG_ANSWER = 420;

export function MadeFiles({ files }: { files: RunSummary["made"] }) {
  const { openDocument } = usePanel();
  const { playSound } = useFolio();
  if (files.length === 0) return null;
  return (
    <ul className="flex flex-wrap gap-1.5" aria-label="Arquivos feitos">
      {files.map((file) => (
        <li key={file.path} className="max-w-full">
          <Button
            type="button"
            size="sm"
            variant="outline"
            className="max-w-full"
            title={file.path}
            onClick={() => {
              playSound("click");
              openDocument({ kind: file.kind, path: file.path });
            }}
          >
            <FileText />
            <span className="truncate">{file.name}</span>
          </Button>
        </li>
      ))}
    </ul>
  );
}

function RunRow({ run, rule }: { run: RunSummary; rule: Rule }) {
  const { continueFromAnswer } = useChatActions();
  const { openDocument } = usePanel();
  const [open, setOpen] = useState(false);
  const Icon = TONE_ICON[run.tone];
  const { answer } = run;
  const long = (answer?.text.length ?? 0) > LONG_ANSWER;

  return (
    <li data-testid="rule-run" data-tone={run.tone} className="flex gap-3 py-4">
      <Icon className={`mt-0.5 size-4 shrink-0 ${TONE_CLASS[run.tone]}`} aria-hidden="true" />
      <div className="flex min-w-0 flex-1 flex-col gap-2.5">
        <div className="text-sm">
          <span className="font-medium">{run.status}</span>
          <span className="text-muted-foreground"> · {formatWhen(run.startedAt)}</span>
          <p className="mt-0.5 text-xs break-words text-muted-foreground" title={run.files.join("\n") || undefined}>
            {[run.why, filesInWords(run.files)].filter(Boolean).join(" · ")}
          </p>
        </div>
        {run.error ? <p className="text-sm text-pretty">{run.error}</p> : null}
        {answer ? (
          <div className="rounded-lg bg-muted/60 px-3 py-2.5 text-sm select-text">
            <div className={long && !open ? "max-h-28 overflow-hidden mask-b-from-60%" : undefined}>
              <ChatMarkdown markdown={answer.text} onOpenDocument={openDocument} />
            </div>
            {long ? (
              <Button
                type="button"
                variant="link"
                size="sm"
                className="mt-1 h-6 px-0"
                aria-expanded={open}
                onClick={() => setOpen(!open)}
              >
                {open ? "Mostrar menos" : "Ver tudo"}
              </Button>
            ) : null}
          </div>
        ) : null}
        <MadeFiles files={run.made} />
        {answer ? (
          <Button
            type="button"
            size="sm"
            variant="outline"
            className="self-start"
            onClick={() =>
              continueFromAnswer({
                agent: answer.agent,
                sessionId: answer.sessionId,
                question: rule.instruction,
                answer: answer.text,
                files: run.files,
                outputs: run.made.map((file) => file.path),
              })
            }
          >
            Continuar no chat
          </Button>
        ) : null}
      </div>
    </li>
  );
}

/** The last times a rule worked. `version` asks for them again. */
export function RuleRuns({ rule, version }: { rule: Rule; version: number }) {
  const [runs, setRuns] = useState<RunSummary[] | null>(null);
  const [problem, setProblem] = useState<string | null>(null);
  const [all, setAll] = useState(false);

  useEffect(() => {
    let current = true;
    flowRuns(rule.id).then(
      (list) => {
        if (!current) return;
        setRuns(list.map((run) => summarizeRun(run, rule.agent)));
        setProblem(null);
      },
      (error) => current && setProblem(refusalInWords(error).text),
    );
    return () => {
      current = false;
    };
  }, [rule.id, rule.agent, version]);

  if (problem) return <p role="alert" className="py-3 text-sm text-destructive">{problem}</p>;
  if (!runs) return <p className="py-3 text-sm text-muted-foreground">Só um instante…</p>;
  if (runs.length === 0) {
    return <p className="py-3 text-sm text-muted-foreground">Ainda não aconteceu nenhuma vez. Os testes não entram aqui.</p>;
  }
  const shown = all ? runs : runs.slice(0, SHOWN_AT_FIRST);
  return (
    <>
      <ul className="divide-y">
        {shown.map((run) => (
          <RunRow key={run.id} run={run} rule={rule} />
        ))}
      </ul>
      {runs.length > shown.length ? (
        <Button type="button" variant="ghost" size="sm" onClick={() => setAll(true)}>
          Ver mais {runs.length - shown.length}
        </Button>
      ) : null}
    </>
  );
}
