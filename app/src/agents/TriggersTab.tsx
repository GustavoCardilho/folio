import { useState } from "react";
import { Plus } from "lucide-react";

import { SuccessCard } from "@/components/SuccessCard";
import { Button } from "@/components/ui/button";
import { Skeleton } from "@/components/ui/skeleton";
import { useChat } from "@/folio/chat";
import { useFolio } from "@/folio/folio";
import { flowEnable, flowSave, type Flow } from "@/flows/api";
import { PageSection } from "@/pages/PageLayout";
import { usePreferences } from "@/settings/preferences";
import { defaultAgent } from "./agents";
import { useFlowsLink } from "./flows-link";
import { RuleCard } from "./RuleCard";
import { RuleForm } from "./RuleForm";
import { blankRule, flowFromRule, RULE_EXAMPLES, type Rule } from "./rules";
import { refusalInWords } from "./runs";
import type { RulesValue } from "./use-rules";

interface Editing {
  rule: Rule;
  base: Flow | null;
}

export function TriggersTab({ rules }: { rules: RulesValue }) {
  const { agents } = useChat();
  const { preferences } = usePreferences();
  const { say, playSound } = useFolio();
  const flows = useFlowsLink();
  const [editing, setEditing] = useState<Editing | null>(null);
  const [saved, setSaved] = useState<{ name: string; on: boolean; isNew: boolean } | null>(null);

  const start = (rule: Rule, base: Flow | null = null) => {
    playSound("click");
    setSaved(null);
    setEditing({ rule, base });
  };

  async function save(rule: Rule, turnOn: boolean) {
    const base = editing?.base ?? null;
    let details = await flowSave(flowFromRule(rule, base));
    rules.replace(details);
    // It is saved from here on: a refusal to turn on must not save it twice.
    setEditing(null);
    if (turnOn) {
      try {
        details = await flowEnable(details.flow.id, true);
        rules.replace(details);
      } catch (error) {
        say({ tone: "error", ...refusalInWords(error) });
      }
    }
    playSound("success");
    setSaved({ name: details.flow.name, on: details.flow.enabled, isNew: base === null });
  }

  const form = editing ? (
    <RuleForm
      key={editing.rule.id || editing.rule.name}
      initial={editing.rule}
      base={editing.base}
      agents={agents}
      defaultAgentId={defaultAgent(agents, preferences.preferredAgent)}
      onCancel={() => setEditing(null)}
      onSave={save}
    />
  ) : null;
  const count = rules.rules?.length ?? 0;

  return (
    <>
      <PageSection
        title="Suas regras"
        description="Quando algo acontecer, eu peço à IA por você. Funcionam enquanto o Folio está aberto."
      >
        <div className="flex flex-col gap-3 pt-1">
          {saved ? (
            <SuccessCard
              title={saved.isNew ? "Pronto! Regra criada" : "Pronto! Regra salva"}
              description={
                saved.on
                  ? `${saved.name} está ligada. Daqui para a frente é comigo.`
                  : `${saved.name} está desligada. Teste e ligue quando quiser.`
              }
              onDismiss={() => setSaved(null)}
            />
          ) : null}
          {editing && !editing.base ? form : null}

          {rules.problem ? (
            <div role="alert" className="flex flex-wrap items-center gap-3 rounded-xl border border-destructive/35 bg-destructive/[0.07] p-4 text-sm">
              <span className="min-w-0 flex-1">{rules.problem.text}</span>
              <Button type="button" size="sm" variant="outline" onClick={() => void rules.reload()}>
                Tentar de novo
              </Button>
            </div>
          ) : rules.rules === null ? (
            <Skeleton className="h-32 rounded-xl" aria-label="Carregando regras" />
          ) : null}

          {count > 0 ? (
            <ul className="flex flex-col gap-3">
              {rules.rules?.map((entry) =>
                editing?.base && editing.rule.id === entry.rule.id ? (
                  <li key={entry.rule.id}>{form}</li>
                ) : (
                  <RuleCard
                    key={entry.rule.id}
                    entry={entry}
                    rules={rules}
                    onEdit={editing ? null : () => start(entry.rule, entry.details.flow)}
                  />
                ),
              )}
            </ul>
          ) : rules.rules && !editing ? (
            <p className="text-sm text-muted-foreground">
              Nenhuma regra ainda. Comece por um dos exemplos abaixo ou crie a sua.
            </p>
          ) : null}

          {!editing ? (
            <Button type="button" className="self-start" onClick={() => start(blankRule())}>
              <Plus />
              Nova regra
            </Button>
          ) : null}
          {rules.others > 0 ? (
            <p className="text-sm text-muted-foreground">
              {rules.others === 1
                ? "Você também tem 1 fluxo com mais passos."
                : `Você também tem ${rules.others} fluxos com mais passos.`}
              {flows ? (
                <Button type="button" variant="link" size="sm" onClick={flows.openList}>
                  Ver em Fluxos
                </Button>
              ) : null}
            </p>
          ) : null}
        </div>
      </PageSection>

      {!editing ? (
        <PageSection title="Exemplos prontos" description="Abrem preenchidos. Mude o que quiser antes de criar.">
          <ul className="grid gap-3 pt-1 sm:grid-cols-3">
            {RULE_EXAMPLES.map((example) => (
              <li key={example.title}>
                <button
                  type="button"
                  onClick={() => start(example.rule)}
                  className="flex h-full w-full flex-col rounded-xl border bg-card p-4 text-left transition-colors outline-none hover:border-primary/45 hover:bg-muted/40 focus-visible:ring-3 focus-visible:ring-ring/50"
                >
                  <span className="text-2xl" aria-hidden="true">{example.emoji}</span>
                  <span className="mt-2 text-sm font-medium">{example.title}</span>
                  <span className="mt-1 text-sm text-pretty text-muted-foreground">{example.description}</span>
                </button>
              </li>
            ))}
          </ul>
        </PageSection>
      ) : null}
    </>
  );
}
