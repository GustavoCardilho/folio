import { useEffect, useState } from "react";
import { AnimateIcon } from "@animate-ui/react/icons";
import { Check, Copy, Eye, FilePlus2, RefreshCw, Send, ShieldCheck } from "lucide-react";

import { openExternal } from "@/api";
import { ExternalLink } from "@/components/animate-ui/icons/external-link";
import { SavedBadge, useSavedConfirmation } from "@/components/SavedBadge";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Skeleton } from "@/components/ui/skeleton";
import type { AgentInfo } from "@/folio/agent-api";
import { useChat } from "@/folio/chat";
import { useFolio } from "@/folio/folio";
import { cn } from "@/lib/utils";
import { PageSection } from "@/pages/PageLayout";
import { usePreferences } from "@/settings/preferences";
import { canBeDefault, defaultAgent, describeAgent, type AgentWords } from "./agents";

const TONE_CLASS: Record<AgentWords["tone"], string> = {
  ready: "border-success-border bg-success-surface text-success-foreground",
  attention: "border-warning/40 bg-warning/12 text-foreground",
  off: "border-border bg-muted text-muted-foreground",
};

function CopyButton({ text }: { text: string }) {
  const { say, playSound } = useFolio();
  const [copied, setCopied] = useState(false);
  useEffect(() => {
    if (!copied) return;
    const timer = window.setTimeout(() => setCopied(false), 1800);
    return () => window.clearTimeout(timer);
  }, [copied]);

  return (
    <Button
      type="button"
      size="sm"
      variant="outline"
      className="shrink-0"
      aria-label={`Copiar ${text}`}
      onClick={() => {
        navigator.clipboard.writeText(text).then(
          () => {
            playSound("click");
            setCopied(true);
          },
          () => say({ tone: "error", text: "Não consegui copiar. Selecione o texto e copie com Ctrl+C." }),
        );
      }}
    >
      {copied ? <Check className="text-success" /> : <Copy />}
      <span aria-live="polite">{copied ? "Copiado" : "Copiar"}</span>
    </Button>
  );
}

function AgentCard({
  agent,
  isDefault,
  onMakeDefault,
}: {
  agent: AgentInfo;
  isDefault: boolean;
  onMakeDefault: () => void;
}) {
  const { say } = useFolio();
  const confirm = useSavedConfirmation();
  const words = describeAgent(agent);
  const link = words.help?.link;

  return (
    <li
      data-testid={`agent-card-${agent.id}`}
      data-agent-state={agent.state}
      className={cn("rounded-xl border bg-card p-5", isDefault && "border-primary/45")}
    >
      <div className="flex flex-wrap items-center gap-x-2.5 gap-y-2">
        <h3 className="font-medium">{agent.name}</h3>
        <span
          className={cn("rounded-full border px-2 py-0.5 text-xs font-medium", TONE_CLASS[words.tone])}
        >
          {words.state}
        </span>
        {agent.version ? (
          <span className="text-xs text-muted-foreground tabular-nums">versão {agent.version}</span>
        ) : null}
        <div className="ml-auto flex items-center gap-2">
          <SavedBadge visible={confirm.saved} />
          {isDefault ? (
            <Badge variant="secondary">Agente padrão</Badge>
          ) : canBeDefault(agent) ? (
            <Button
              type="button"
              size="sm"
              variant="outline"
              onClick={() => {
                onMakeDefault();
                confirm.markSaved();
              }}
            >
              Usar como padrão
            </Button>
          ) : null}
        </div>
      </div>
      <p className="mt-1.5 text-sm text-pretty text-muted-foreground">{words.text}</p>

      {words.help ? (
        <div className="mt-3 rounded-lg bg-muted/60 p-3">
          <p className="text-xs text-muted-foreground">{words.help.text}</p>
          <div className="mt-1.5 flex items-center justify-between gap-3">
            <code className="min-w-0 font-mono text-[13px] break-all select-text">
              {words.help.command ?? link}
            </code>
            {link ? (
              <AnimateIcon animateOnHover asChild>
                <Button
                  type="button"
                  size="sm"
                  variant="outline"
                  className="shrink-0"
                  onClick={() => {
                    openExternal(link).catch((err) =>
                      say({
                        tone: "error",
                        text: "Não consegui abrir esse link.",
                        detail: err instanceof Error ? err.message : String(err),
                      }),
                    );
                  }}
                >
                  <ExternalLink />
                  Abrir site
                </Button>
              </AnimateIcon>
            ) : words.help.command ? (
              <CopyButton text={words.help.command} />
            ) : null}
          </div>
        </div>
      ) : null}
    </li>
  );
}

const PROMISES = [
  { icon: Eye, title: "Só lê o que está na conversa", text: "Os agentes leem apenas os arquivos que você manda e as pastas onde eles estão." },
  { icon: FilePlus2, title: "Só age pelo Folio", text: "Eles usam as ferramentas daqui, como converter, dividir e numerar. Nada de outros programas." },
  { icon: ShieldCheck, title: "Nunca apaga nem substitui", text: "Todo resultado é um arquivo novo. Os seus continuam como estavam." },
  { icon: Send, title: "O pedido vai para o provedor", text: "O que você escreve e o que o agente lê vai para a empresa dele, com a sua conta." },
];

export function AgentsTab() {
  const { agents, loadingAgents, refreshAgents, activeChat, selectAgent } = useChat();
  const { preferences, setPreference } = usePreferences();
  const { say, playSound } = useFolio();
  const chosen = defaultAgent(agents, preferences.preferredAgent);

  const makeDefault = (agent: AgentInfo) => {
    playSound("toggle");
    // An empty chat follows the choice; a conversation keeps who it is with.
    if (activeChat.messages.length === 0) selectAgent(agent.id);
    else setPreference("preferredAgent", agent.id);
  };

  return (
    <>
      <PageSection
        title="Seus agentes"
        description="O Folio usa os agentes instalados neste computador, com o seu login. O padrão atende as conversas novas e as regras."
      >
        {agents.length === 0 ? (
          loadingAgents ? (
            <div className="flex flex-col gap-3" aria-busy="true" aria-label="Procurando agentes">
              {[0, 1, 2].map((i) => (
                <Skeleton key={i} className="h-24 rounded-xl" />
              ))}
            </div>
          ) : (
            <p className="text-sm text-muted-foreground">Não consegui procurar os agentes. Verifique de novo.</p>
          )
        ) : (
          <ul className="flex flex-col gap-3">
            {agents.map((agent) => (
              <AgentCard
                key={agent.id}
                agent={agent}
                isDefault={agent.id === chosen}
                onMakeDefault={() => makeDefault(agent)}
              />
            ))}
          </ul>
        )}
        <div className="mt-4 flex flex-wrap items-center gap-3">
          <Button
            type="button"
            variant="outline"
            disabled={loadingAgents}
            onClick={() => {
              playSound("click");
              void refreshAgents().then(() => say({ tone: "info", text: "Olhei de novo. O estado de cada agente está atualizado." }));
            }}
          >
            <RefreshCw className={cn(loadingAgents && "animate-spin motion-reduce:animate-none")} />
            {loadingAgents ? "Verificando…" : "Verificar de novo"}
          </Button>
          <span className="text-xs text-muted-foreground">Instalou ou entrou agora? Verifique de novo.</span>
        </div>
      </PageSection>

      <PageSection title="O que os agentes podem fazer">
        <ul className="grid gap-x-8 gap-y-5 pt-1 sm:grid-cols-2">
          {PROMISES.map(({ icon: Icon, title, text }) => (
            <li key={title} className="flex gap-3">
              <Icon className="mt-0.5 size-4 shrink-0 text-primary" aria-hidden="true" />
              <div>
                <p className="text-sm font-medium">{title}</p>
                <p className="mt-0.5 text-sm text-pretty text-muted-foreground">{text}</p>
              </div>
            </li>
          ))}
        </ul>
      </PageSection>
    </>
  );
}
