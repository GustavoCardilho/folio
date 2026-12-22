import { useId, useState } from "react";
import { ChevronDown, LoaderCircle, Pencil, Play, Trash2, TriangleAlert, Workflow } from "lucide-react";

import { SavedBadge, useSavedConfirmation } from "@/components/SavedBadge";
import { SuccessCard, type SuccessCardAction } from "@/components/SuccessCard";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import { Switch } from "@/components/ui/switch";
import { useFolio } from "@/folio/folio";
import { flowCancel, flowEnable, flowOpenTestFolder, flowRemove, flowRun } from "@/flows/api";
import { cn } from "@/lib/utils";
import { usePanel } from "@/panel/panel";
import { useFlowsLink } from "./flows-link";
import { pickRuleFile } from "./pick";
import { RuleRuns } from "./RuleRuns";
import {
  AGENT_WORDS,
  agentPhrase,
  DISABLED_WORDS,
  problemInWords,
  startsFromFiles,
  whenPhrase,
  type RuleEntry,
} from "./rules";
import { isTestRunning, refusalInWords, type TestRunState } from "./runs";
import type { RulesValue } from "./use-rules";

function TestResult({ test, onClose }: { test: TestRunState; onClose: () => void }) {
  const { openDocument } = usePanel();
  const { say } = useFolio();
  const complain = (error: unknown) => say({ tone: "error", ...refusalInWords(error) });

  if (isTestRunning(test)) {
    return (
      <div role="status" className="flex items-center gap-3 rounded-lg bg-muted/60 px-3 py-2.5 text-sm">
        <LoaderCircle className="size-4 shrink-0 animate-spin text-primary motion-reduce:animate-none" aria-hidden="true" />
        <span className="min-w-0 flex-1 break-words">
          {test.status === "waiting" ? "O teste está na fila" : "Testando"}
          {test.fileName ? ` com ${test.fileName}` : ""}…
        </span>
        <Button type="button" size="sm" variant="outline" onClick={() => void flowCancel(test.runId).catch(complain)}>
          Parar
        </Button>
      </div>
    );
  }
  const [first] = test.made;
  const folder: SuccessCardAction = {
    label: "Abrir pasta do teste",
    onClick: () => void flowOpenTestFolder(test.folder).catch(complain),
  };
  const worked = test.status === "done";
  return (
    <SuccessCard
      tone={worked ? "success" : test.status === "stopped" ? "partial" : "error"}
      title={worked ? "O teste deu certo" : test.status === "stopped" ? "O teste parou" : "O teste não deu certo"}
      description={worked ? (test.answer ?? undefined) : (test.error ?? undefined)}
      facts={[
        ...(test.fileName ? [{ label: "Arquivo", value: test.fileName }] : []),
        ...test.made.map((file) => ({ label: "Feito", value: file.name })),
      ]}
      primaryAction={
        first ? { label: "Ver resultado", onClick: () => openDocument({ kind: first.kind, path: first.path }) } : undefined
      }
      secondaryActions={first ? [folder] : []}
      onDismiss={onClose}
    />
  );
}

export function RuleCard({
  entry,
  rules,
  onEdit,
}: {
  entry: RuleEntry;
  rules: RulesValue;
  /** `null` while another rule is open in the form. */
  onEdit: (() => void) | null;
}) {
  const { rule, details } = entry;
  const { say, playSound } = useFolio();
  const flows = useFlowsLink();
  const confirm = useSavedConfirmation();
  const titleId = useId();
  const [busy, setBusy] = useState(false);
  const [showRuns, setShowRuns] = useState(false);
  const [asking, setAsking] = useState(false);
  const test = rules.tests[rule.id];
  const { lead, what } = whenPhrase(rule.when);
  const toReview = rule.createdBy === "chat" && !rule.enabled;

  /** Runs `work`, and says why when it is refused. */
  async function attempt(work: () => Promise<void>) {
    setBusy(true);
    try {
      await work();
    } catch (error) {
      say({ tone: "error", ...refusalInWords(error) });
    } finally {
      setBusy(false);
    }
  }

  const toggle = (enabled: boolean) =>
    attempt(async () => {
      rules.replace(await flowEnable(rule.id, enabled));
      playSound("toggle");
      confirm.markSaved();
    });

  /** `null`: the user gave up choosing. */
  async function chooseFiles(): Promise<string[] | null> {
    const kinds = startsFromFiles(rule.when);
    if (!kinds) return [];
    const file = await pickRuleFile(kinds);
    return file ? [file] : null;
  }

  const runTest = () =>
    attempt(async () => {
      playSound("click");
      const files = await chooseFiles();
      if (files) await rules.test(rule, files[0] ?? null);
    });

  const runNow = () =>
    attempt(async () => {
      playSound("click");
      const files = await chooseFiles();
      if (!files) return;
      await flowRun(rule.id, files);
      setShowRuns(true);
    });

  const remove = () =>
    attempt(async () => {
      setAsking(false);
      await flowRemove(rule.id);
      await rules.reload();
      say({ tone: "success", text: `Apaguei a regra ${rule.name}. Seus arquivos continuam onde estavam.` });
    });

  return (
    <li
      data-testid="rule-card"
      aria-labelledby={titleId}
      className={cn("flex flex-col gap-4 rounded-xl border bg-card p-5", toReview && "border-primary/45")}
    >
      <div className="flex items-start gap-4">
        <div className="min-w-0 flex-1">
          <div className="flex flex-wrap items-center gap-x-2 gap-y-1">
            <h3 id={titleId} className="font-medium break-words">{rule.name}</h3>
            {rule.createdBy === "chat" ? (
              <Badge variant="secondary">
                {toReview ? "Criado pelo Folio: revise e ligue" : "Criado pelo Folio"}
              </Badge>
            ) : null}
          </div>
          <p className="mt-2 text-sm leading-relaxed text-pretty break-words">
            {lead} <strong className="font-medium">{what}</strong>
            <span aria-hidden="true" className="text-muted-foreground"> → </span>
            {agentPhrase(rule.agent)} <strong className="font-medium">{AGENT_WORDS[rule.agent]}</strong>:{" "}
            <span className="line-clamp-3 text-muted-foreground">{rule.instruction}</span>
          </p>
        </div>
        <div className="flex shrink-0 items-center gap-2">
          <SavedBadge visible={confirm.saved} label={rule.enabled ? "Ligada" : "Desligada"} />
          <Switch
            checked={rule.enabled}
            disabled={busy}
            aria-label={`${rule.name}: ${rule.enabled ? "ligada" : "desligada"}`}
            onCheckedChange={(on) => void toggle(on)}
          />
        </div>
      </div>

      {details.disabledReason && !rule.enabled ? (
        <p className="flex gap-2.5 rounded-lg border border-warning/40 bg-warning/10 px-3 py-2.5 text-sm text-pretty">
          <TriangleAlert className="mt-0.5 size-4 shrink-0 text-warning" aria-hidden="true" />
          {DISABLED_WORDS[details.disabledReason]}
        </p>
      ) : details.problems.length > 0 ? (
        <p className="text-sm text-destructive">{problemInWords(details.problems[0]).text}</p>
      ) : null}

      {test ? <TestResult test={test} onClose={() => rules.closeTest(rule.id)} /> : null}

      <div className="-ml-2 flex flex-wrap items-center gap-1">
        <Button
          type="button"
          size="sm"
          variant="ghost"
          disabled={busy || (test !== undefined && isTestRunning(test))}
          onClick={() => void runTest()}
        >
          <Play />
          Testar agora
        </Button>
        {rule.when.kind === "manual" ? (
          <Button type="button" size="sm" variant="ghost" disabled={busy} onClick={() => void runNow()}>
            Pedir agora
          </Button>
        ) : null}
        <Button type="button" size="sm" variant="ghost" disabled={busy || !onEdit} onClick={onEdit ?? undefined}>
          <Pencil />
          Editar
        </Button>
        {flows ? (
          <Button type="button" size="sm" variant="ghost" onClick={() => flows.openFlow(rule.id)}>
            <Workflow />
            Abrir como fluxo
          </Button>
        ) : null}
        <Button
          type="button"
          size="sm"
          variant="ghost"
          disabled={busy}
          className="text-destructive hover:bg-destructive/10 hover:text-destructive"
          onClick={() => setAsking(true)}
        >
          <Trash2 />
          Apagar
        </Button>
        <Button
          type="button"
          size="sm"
          variant="ghost"
          aria-expanded={showRuns}
          className="text-muted-foreground sm:ml-auto"
          onClick={() => setShowRuns(!showRuns)}
        >
          Últimas vezes
          <ChevronDown className={cn("transition-transform motion-reduce:transition-none", showRuns && "rotate-180")} />
        </Button>
      </div>

      {showRuns ? (
        <div className="-mt-2 border-t">
          <RuleRuns rule={rule} version={rules.runVersion(rule.id)} />
        </div>
      ) : null}

      <Dialog open={asking} onOpenChange={setAsking}>
        <DialogContent showCloseButton={false}>
          <DialogHeader>
            <DialogTitle>Apagar a regra {rule.name}?</DialogTitle>
            <DialogDescription>
              Ela para de funcionar e as últimas vezes somem. Os arquivos que ela fez continuam onde estão.
            </DialogDescription>
          </DialogHeader>
          <DialogFooter>
            <Button type="button" variant="outline" onClick={() => setAsking(false)}>
              Manter
            </Button>
            <Button type="button" variant="destructive" onClick={() => void remove()}>
              Apagar regra
            </Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>
    </li>
  );
}
