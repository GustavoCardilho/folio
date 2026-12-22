import {
  memo,
  useCallback,
  useEffect,
  useMemo,
  useRef,
  useState,
  type DragEvent,
  type KeyboardEvent,
} from "react";
import { AnimateIcon } from "@animate-ui/react/icons";
import {
  ArrowDown,
  ArrowUp,
  BookOpen,
  Check,
  ChevronDown,
  CircleAlert,
  Copy,
  ExternalLink,
  FileText,
  History,
  Info,
  LoaderCircle,
  Paperclip,
  Plus,
  RefreshCw,
  ShieldAlert,
  Square,
  Trash2,
  X as XIcon,
} from "lucide-react";

import { openExternal, pickChatFiles, registerDropZone } from "@/api";
import { useNavigation } from "@/app/navigation";
import { X } from "@/components/animate-ui/icons/x";
import { Button } from "@/components/ui/button";
import { Popover, PopoverContent, PopoverTrigger } from "@/components/ui/popover";
import { Separator } from "@/components/ui/separator";
import { Tooltip, TooltipContent, TooltipTrigger } from "@/components/ui/tooltip";
import type { AgentInfo, AgentState } from "@/folio/agent-api";
import { useChat } from "@/folio/chat";
import {
  AGENT_DISPLAY_NAMES,
  basenameOfPath,
  buildSuggestions,
  documentKindForPath,
  extractDocumentPaths,
  formatAgentError,
  formatUnsupportedReason,
  isInlineChip,
  type ChatMessage,
  type ChatSession,
  type ChatToolStep,
} from "@/folio/chat-logic";
import { ChatMarkdown } from "@/folio/ChatMarkdown";
import { useFolio } from "@/folio/folio";
import { FolioFeed } from "@/folio/FolioFeed";
import { Mascot } from "@/folio/Mascot";
import { cn } from "@/lib/utils";
import { usePanel } from "@/panel/panel";

export interface ChatPanelProps {
  onClose: () => void;
}

const AGENT_DOT: Record<AgentState, string> = {
  ready: "bg-success",
  signed_out: "bg-warning",
  not_installed: "bg-muted-foreground/45",
  unknown: "bg-muted-foreground/60",
  unsupported: "bg-destructive/70",
};

const AGENT_STATE_LABEL: Record<AgentState, string> = {
  ready: "Pronto",
  signed_out: "Sem login",
  not_installed: "Não instalado",
  unknown: "Status incerto",
  unsupported: "Indisponível",
};

function formatRelativeTime(timestamp: number): string {
  const diffSec = Math.max(0, Math.floor((Date.now() - timestamp) / 1000));
  if (diffSec < 60) return "agora";
  const mins = Math.floor(diffSec / 60);
  if (mins < 60) return `${mins} min`;
  const hours = Math.floor(mins / 60);
  if (hours < 24) return `${hours} h`;
  const days = Math.floor(hours / 24);
  if (days === 1) return "ontem";
  return `${days} d`;
}

function CopyCommandButton({ command }: { command: string }) {
  const [copied, setCopied] = useState(false);
  const { playSound } = useFolio();

  useEffect(() => {
    if (!copied) return;
    const timer = window.setTimeout(() => setCopied(false), 1800);
    return () => window.clearTimeout(timer);
  }, [copied]);

  const copy = () => {
    void navigator.clipboard.writeText(command).then(() => {
      playSound("click");
      setCopied(true);
    });
  };

  return (
    <Button
      type="button"
      size="xs"
      variant="outline"
      className="h-6 gap-1 rounded-md px-2 text-[11px]"
      onClick={copy}
    >
      {copied ? <Check className="size-3 text-success" /> : <Copy className="size-3" />}
      {copied ? "Copiado" : "Copiar"}
    </Button>
  );
}

function AgentPicker({
  agents,
  loading,
  selectedAgentId,
  onSelect,
  onRefresh,
  disabled,
}: {
  agents: AgentInfo[];
  loading: boolean;
  selectedAgentId: string | null;
  onSelect: (id: AgentInfo["id"]) => void;
  onRefresh: () => void;
  disabled: boolean;
}) {
  const { say } = useFolio();
  const [open, setOpen] = useState(false);
  const current = agents.find((a) => a.id === selectedAgentId);
  const label =
    current?.name ??
    (selectedAgentId ? AGENT_DISPLAY_NAMES[selectedAgentId as AgentInfo["id"]] : null) ??
    "Agente";
  const dot = current ? AGENT_DOT[current.state] : "bg-muted-foreground/50";

  const openInstallUrl = (url: string) => {
    void openExternal(url).catch((err) => {
      say({
        tone: "error",
        text: "Não consegui abrir esse link.",
        detail: err instanceof Error ? err.message : String(err),
      });
    });
  };

  return (
    <Popover open={open} onOpenChange={setOpen}>
      <PopoverTrigger asChild>
        <Button
          type="button"
          variant="ghost"
          size="sm"
          disabled={disabled}
          data-testid="chat-agent-picker"
          className="h-8 max-w-44 gap-1.5 px-2 text-xs font-medium"
          aria-label={`Agente atual: ${label}`}
        >
          <span className={cn("size-2 shrink-0 rounded-full", dot)} aria-hidden="true" />
          <span className="truncate">{label}</span>
          <ChevronDown className="size-3.5 shrink-0 text-muted-foreground" aria-hidden="true" />
        </Button>
      </PopoverTrigger>
      <PopoverContent align="start" aria-label="Agente de IA">
        <div className="flex items-center justify-between px-2 py-1">
          <span className="text-xs font-medium text-muted-foreground">
            Agente de IA
          </span>
          <Button
            type="button"
            variant="ghost"
            size="xs"
            disabled={loading}
            data-testid="chat-agent-refresh"
            className="h-6 gap-1 px-1.5 text-[11px] text-muted-foreground"
            onClick={onRefresh}
          >
            <RefreshCw className={cn("size-3", loading && "animate-spin motion-reduce:animate-none")} />
            Atualizar
          </Button>
        </div>
        <Separator className="my-1" />

        {agents.length === 0 ? (
          <div className="px-2 py-3 text-xs text-muted-foreground">
            {loading ? "Procurando agentes instalados…" : "Nenhum agente detectado."}
          </div>
        ) : (
          agents.map((agent) => {
            const selectable = agent.state === "ready" || agent.state === "unknown";
            const isSelected = agent.id === selectedAgentId;
            const isUrl = /^https?:\/\//i.test(agent.installHint);

            return (
              <div
                key={agent.id}
                data-testid={`agent-option-${agent.id}`}
                data-agent-state={agent.state}
                className="rounded-md"
              >
                <button
                  type="button"
                  disabled={!selectable}
                  aria-pressed={isSelected}
                  onClick={() => {
                    setOpen(false);
                    onSelect(agent.id);
                  }}
                  className="flex w-full items-center justify-between gap-2 rounded-md px-2 py-1.5 text-left text-sm outline-none enabled:hover:bg-accent focus-visible:ring-2 focus-visible:ring-ring/50 disabled:text-muted-foreground"
                >
                  <div className="flex min-w-0 items-center gap-2">
                    <span
                      className={cn("size-2 shrink-0 rounded-full", AGENT_DOT[agent.state])}
                      aria-hidden="true"
                    />
                    <span className="truncate font-medium">{agent.name}</span>
                    {agent.version ? (
                      <span className="truncate text-[11px] text-muted-foreground">
                        {agent.version}
                      </span>
                    ) : null}
                  </div>
                  <div className="flex shrink-0 items-center gap-1.5">
                    <span className="text-[11px] text-muted-foreground">
                      {AGENT_STATE_LABEL[agent.state]}
                    </span>
                    {isSelected ? <Check className="size-3.5 text-primary" /> : null}
                  </div>
                </button>

                {agent.state === "signed_out" ? (
                  <div className="mx-1.5 mb-1.5 flex items-center justify-between gap-2 rounded-md bg-muted/60 px-2 py-1.5 text-[11px]">
                    <div className="min-w-0">
                      <span className="block text-muted-foreground">Rode no terminal:</span>
                      <code className="font-mono text-foreground">{agent.loginCommand}</code>
                    </div>
                    <CopyCommandButton command={agent.loginCommand} />
                  </div>
                ) : null}

                {agent.state === "not_installed" ? (
                  <div className="mx-1.5 mb-1.5 flex items-center justify-between gap-2 rounded-md bg-muted/60 px-2 py-1.5 text-[11px]">
                    <div className="min-w-0">
                      <span className="block text-muted-foreground">Como instalar:</span>
                      <span className="block font-mono break-words text-foreground">
                        {agent.installHint}
                      </span>
                    </div>
                    {isUrl ? (
                      <Button
                        type="button"
                        size="xs"
                        variant="outline"
                        className="h-6 gap-1 px-2 text-[11px]"
                        onClick={() => openInstallUrl(agent.installHint)}
                      >
                        <ExternalLink className="size-3" />
                        Site
                      </Button>
                    ) : (
                      <CopyCommandButton command={agent.installHint} />
                    )}
                  </div>
                ) : null}

                {agent.state === "unsupported" ? (
                  <p className="mx-1.5 mb-1.5 rounded-md bg-muted/60 px-2 py-1.5 text-[11px] text-muted-foreground">
                    {formatUnsupportedReason(agent.reason)}
                  </p>
                ) : null}
              </div>
            );
          })
        )}
      </PopoverContent>
    </Popover>
  );
}

function HistoryMenu({
  chats,
  activeChatId,
  onSwitch,
  onDelete,
  onClearAll,
}: {
  chats: ChatSession[];
  activeChatId: string;
  onSwitch: (id: string) => void;
  onDelete: (id: string) => void;
  onClearAll: () => void;
}) {
  const [open, setOpenState] = useState(false);
  const [confirming, setConfirming] = useState(false);
  const saved = chats.filter((c) => c.messages.length > 0);
  const setOpen = (next: boolean) => {
    setOpenState(next);
    setConfirming(false);
  };

  return (
    <Popover open={open} onOpenChange={setOpen}>
      <Tooltip>
        <TooltipTrigger asChild>
          <PopoverTrigger asChild>
            <Button
              type="button"
              variant="ghost"
              size="icon-sm"
              data-testid="chat-history-button"
              className="shrink-0 text-muted-foreground"
              aria-label="Histórico de conversas"
            >
              <History className="size-4" />
            </Button>
          </PopoverTrigger>
        </TooltipTrigger>
        <TooltipContent side="bottom">Conversas recentes ({saved.length})</TooltipContent>
      </Tooltip>

      <PopoverContent align="end" aria-label="Últimas conversas">
        <div className="flex items-center justify-between px-2 py-1">
          <span className="text-xs font-medium text-muted-foreground">
            Últimas conversas
          </span>
          {saved.length > 0 ? (
            <Button
              type="button"
              variant="ghost"
              size="xs"
              data-testid="chat-clear-all"
              className="h-6 px-1.5 text-[11px] text-destructive hover:bg-destructive/10 hover:text-destructive"
              onClick={() => {
                if (!confirming) {
                  setConfirming(true);
                  return;
                }
                setOpen(false);
                onClearAll();
              }}
            >
              {confirming ? "Apagar todas mesmo?" : "Limpar tudo"}
            </Button>
          ) : null}
        </div>
        <Separator className="my-1" />

        <div className="max-h-72 overflow-y-auto">
          {saved.length === 0 ? (
            <p className="px-2 py-3 text-xs text-muted-foreground">
              Suas conversas vão aparecer aqui.
            </p>
          ) : null}
          {saved.map((chat) => {
            const active = chat.id === activeChatId;
            return (
              <div
                key={chat.id}
                className={cn(
                  "group flex items-center gap-1 rounded-md pr-1",
                  active && "bg-accent/70",
                )}
              >
                <button
                  type="button"
                  aria-current={active ? "true" : undefined}
                  onClick={() => {
                    setOpen(false);
                    onSwitch(chat.id);
                  }}
                  className="flex min-w-0 flex-1 flex-col items-start gap-0.5 rounded-md px-2 py-1.5 text-left outline-none hover:bg-accent focus-visible:ring-2 focus-visible:ring-ring/50"
                >
                  <span className="w-full truncate text-xs font-medium">{chat.title}</span>
                  <span className="text-[11px] text-muted-foreground">
                    {AGENT_DISPLAY_NAMES[chat.agent]} · {formatRelativeTime(chat.updatedAt)}
                  </span>
                </button>
                <Button
                  type="button"
                  variant="ghost"
                  size="icon-xs"
                  aria-label={`Apagar conversa ${chat.title}`}
                  data-testid={`delete-chat-${chat.id}`}
                  className="shrink-0 text-muted-foreground opacity-60 hover:text-destructive group-hover:opacity-100"
                  onClick={() => onDelete(chat.id)}
                >
                  <Trash2 className="size-3.5" />
                </Button>
              </div>
            );
          })}
        </div>
      </PopoverContent>
    </Popover>
  );
}

function ToolSteps({ tools }: { tools: readonly ChatToolStep[] }) {
  if (tools.length === 0) return null;
  return (
    <ul className="mb-2 flex flex-col gap-1" aria-label="Passos executados">
      {tools.map((step) => (
        <li
          key={step.id}
          data-testid="chat-tool-step"
          data-tool-status={step.status}
          className="flex items-center gap-1.5 text-xs text-muted-foreground"
        >
          {step.status === "running" ? (
            <LoaderCircle className="size-3.5 shrink-0 animate-spin text-primary motion-reduce:animate-none" />
          ) : step.status === "done" ? (
            <Check className="size-3.5 shrink-0 text-success" />
          ) : step.status === "denied" ? (
            <ShieldAlert className="size-3.5 shrink-0 text-warning" />
          ) : (
            <CircleAlert className="size-3.5 shrink-0 text-destructive" />
          )}
          <span className="truncate">{step.label}</span>
          {step.status === "denied" ? (
            <span className="shrink-0 text-[11px] text-warning">· bloqueado</span>
          ) : null}
        </li>
      ))}
    </ul>
  );
}

function DocumentChips({
  paths,
  onOpen,
}: {
  paths: readonly { path: string; kind: "pdf" | "note"; name: string }[];
  onOpen: (doc: { kind: "pdf" | "note"; path: string }) => void;
}) {
  if (paths.length === 0) return null;
  return (
    <div className="mt-2.5 flex flex-wrap gap-1.5" data-testid="chat-doc-chips">
      {paths.map((doc) => (
        <button
          key={doc.path}
          type="button"
          title={doc.path}
          onClick={() => onOpen({ kind: doc.kind, path: doc.path })}
          className="inline-flex max-w-full items-center gap-1.5 rounded-lg border border-border/80 bg-background px-2.5 py-1 text-xs font-medium text-foreground shadow-2xs transition-colors hover:border-primary/45 hover:bg-primary/[0.06] focus-visible:ring-2 focus-visible:ring-ring"
        >
          {doc.kind === "pdf" ? (
            <FileText className="size-3.5 shrink-0 text-primary" aria-hidden="true" />
          ) : (
            <BookOpen className="size-3.5 shrink-0 text-primary" aria-hidden="true" />
          )}
          <span className="truncate">{doc.name}</span>
        </button>
      ))}
    </div>
  );
}

const MessageRow = memo(function MessageRow({
  message,
  agents,
  canRetry,
  onOpenDocument,
  onSwitchAgent,
  onRefreshAgents,
  onRetry,
}: {
  message: ChatMessage;
  agents: AgentInfo[];
  /** Only the last answer can be asked again. */
  canRetry: boolean;
  onOpenDocument: (doc: { kind: "pdf" | "note"; path: string }) => void;
  onSwitchAgent: (id: AgentInfo["id"]) => void;
  onRefreshAgents: () => void;
  onRetry: (messageId: string) => void;
}) {
  const { say } = useFolio();
  const [showDetail, setShowDetail] = useState(false);

  const handleLinkError = useCallback(
    (detail: string) => {
      say({ tone: "error", text: "Não consegui abrir esse link.", detail });
    },
    [say],
  );

  if (message.role === "notice") {
    return (
      <div
        role="status"
        data-testid="chat-notice"
        className="mx-auto my-1 max-w-[92%] rounded-xl border border-border/70 bg-muted/50 px-3 py-2 text-center text-xs text-muted-foreground"
      >
        {message.text}
      </div>
    );
  }

  if (message.role === "user") {
    const sharedChips: { path: string; label: string }[] = [];
    if (message.openDocument) {
      sharedChips.push({
        path: message.openDocument.path,
        label: basenameOfPath(message.openDocument.path),
      });
    }
    for (const att of message.attachments ?? []) {
      if (!sharedChips.some((c) => c.path === att)) {
        sharedChips.push({ path: att, label: basenameOfPath(att) });
      }
    }

    return (
      <div className="flex flex-col items-end gap-1" data-testid="chat-message-user">
        {sharedChips.length > 0 ? (
          <div className="flex max-w-[88%] flex-wrap justify-end gap-1">
            {sharedChips.map((chip) => (
              <span
                key={chip.path}
                title={chip.path}
                className="inline-flex max-w-44 items-center gap-1 rounded-md border border-border/70 bg-muted/60 px-2 py-0.5 text-[11px] text-muted-foreground"
              >
                <Paperclip className="size-2.5 shrink-0" aria-hidden="true" />
                <span className="truncate">{chip.label}</span>
              </span>
            ))}
          </div>
        ) : null}
        <div className="max-w-[88%] rounded-2xl rounded-br-sm bg-primary px-3.5 py-2.5 text-sm leading-relaxed whitespace-pre-wrap break-words text-primary-foreground shadow-2xs select-text">
          {message.text}
        </div>
      </div>
    );
  }

  // Assistant message
  const answeredBy = message.agent
    ? (agents.find((a) => a.id === message.agent) ?? {
        id: message.agent,
        name: AGENT_DISPLAY_NAMES[message.agent],
      })
    : undefined;
  const readyAlternatives = useMemo(
    () => agents.filter((a) => a.state === "ready" && a.id !== message.agent),
    [agents, message.agent],
  );

  const docChips = useMemo(() => {
    const combined: { path: string; kind: "pdf" | "note"; name: string }[] = [];
    const seen = new Set<string>();
    for (const output of message.outputs ?? []) {
      const kind = documentKindForPath(output);
      if (!kind || seen.has(output)) continue;
      seen.add(output);
      combined.push({ path: output, kind, name: basenameOfPath(output) });
    }
    // Paths in an answer still being written are read once, when it ends.
    for (const extracted of message.streaming ? [] : extractDocumentPaths(message.text)) {
      if (seen.has(extracted.path)) continue;
      seen.add(extracted.path);
      combined.push(extracted);
    }
    return combined.filter((doc) => !isInlineChip(message.text, doc.path));
  }, [message.outputs, message.streaming, message.text]);

  const errorCopy = message.error
    ? formatAgentError(message.error.code, message.error.detail, answeredBy, readyAlternatives)
    : null;

  return (
    <div className="flex flex-col items-start gap-1" data-testid="chat-message-assistant">
      <div className="w-full max-w-[96%] rounded-2xl rounded-bl-sm border border-border/70 bg-card px-3.5 py-2.5 shadow-2xs">
        {message.tools && message.tools.length > 0 ? <ToolSteps tools={message.tools} /> : null}

        {message.text.trim().length > 0 ? (
          <ChatMarkdown
            markdown={message.text}
            streaming={message.streaming}
            onOpenDocument={onOpenDocument}
            onLinkError={handleLinkError}
          />
        ) : message.streaming ? (
          <div className="flex items-center gap-2 py-0.5 text-xs text-muted-foreground">
            <LoaderCircle className="size-3.5 animate-spin text-primary motion-reduce:animate-none" />
            <span>Pensando…</span>
          </div>
        ) : null}

        {message.denied && !message.text.trim() ? (
          <div
            role="status"
            data-testid="chat-denied-notice"
            className="flex items-start gap-2 rounded-xl border border-warning/40 bg-warning/10 px-3 py-2.5 text-xs text-foreground"
          >
            <ShieldAlert className="mt-0.5 size-4 shrink-0 text-warning" aria-hidden="true" />
            <p className="text-pretty">
              Parei aqui: o agente tentou fazer algo que eu não permito. Peça de outro jeito ou
              faça direto na ferramenta.
            </p>
          </div>
        ) : null}

        {!message.streaming &&
        !message.error &&
        !message.denied &&
        (message.stopped || !message.text.trim()) ? (
          <p
            data-testid="chat-stopped-notice"
            className={cn("text-xs text-muted-foreground", message.text.trim() && "mt-2")}
          >
            {message.stopped
              ? "Você parou esta resposta."
              : docChips.length > 0
                ? "Pronto!"
                : "O agente terminou sem escrever uma resposta."}
          </p>
        ) : null}

        {errorCopy ? (
          <div
            role="alert"
            data-testid="chat-error-box"
            data-error-code={message.error?.code}
            className="mt-2 flex flex-col gap-2 rounded-xl border border-destructive/30 bg-destructive/[0.07] px-3 py-2.5 text-xs text-foreground"
          >
            <div className="flex items-start gap-2">
              <CircleAlert className="mt-0.5 size-4 shrink-0 text-destructive" aria-hidden="true" />
              <div className="min-w-0 flex-1">
                <p className="font-medium text-pretty">{errorCopy.message}</p>
                {errorCopy.hint ? (
                  <p className="mt-0.5 text-muted-foreground text-pretty">{errorCopy.hint}</p>
                ) : null}
              </div>
            </div>

            {errorCopy.command ? (
              <div className="flex items-center justify-between gap-2 rounded-lg bg-background/80 px-2.5 py-1.5">
                <code className="truncate font-mono text-[11px]">{errorCopy.command}</code>
                <CopyCommandButton command={errorCopy.command} />
              </div>
            ) : null}

            {errorCopy.installHint ? (
              <div className="flex items-center justify-between gap-2 rounded-lg bg-background/80 px-2.5 py-1.5">
                <code className="truncate font-mono text-[11px]">{errorCopy.installHint}</code>
                {/^https?:\/\//i.test(errorCopy.installHint) ? (
                  <Button
                    type="button"
                    size="xs"
                    variant="outline"
                    className="h-6 gap-1 px-2 text-[11px]"
                    onClick={() => void openExternal(errorCopy.installHint!)}
                  >
                    <ExternalLink className="size-3" />
                    Abrir
                  </Button>
                ) : (
                  <CopyCommandButton command={errorCopy.installHint} />
                )}
              </div>
            ) : null}

            <div className="flex flex-wrap items-center gap-1.5">
              {(canRetry ? readyAlternatives : []).map((alt) => (
                <Button
                  key={alt.id}
                  type="button"
                  size="xs"
                  variant="outline"
                  className="h-6 rounded-full bg-background/80 px-2.5 text-[11px]"
                  onClick={() => onSwitchAgent(alt.id)}
                >
                  Usar {alt.name}
                </Button>
              ))}
              {message.error?.code === "signed_out" || message.error?.code === "not_installed" ? (
                <Button
                  type="button"
                  size="xs"
                  variant="ghost"
                  className="h-6 px-2 text-[11px]"
                  onClick={onRefreshAgents}
                >
                  <RefreshCw className="size-3" />
                  Atualizar
                </Button>
              ) : null}
              {canRetry ? (
                <Button
                  type="button"
                  size="xs"
                  variant="ghost"
                  className="h-6 px-2 text-[11px]"
                  onClick={() => onRetry(message.id)}
                >
                  Tentar de novo
                </Button>
              ) : null}
              {errorCopy.detail ? (
                <Button
                  type="button"
                  size="xs"
                  variant="ghost"
                  className="h-6 px-2 text-[11px] text-muted-foreground"
                  onClick={() => setShowDetail((v) => !v)}
                >
                  {showDetail ? "Ocultar detalhes" : "Ver detalhes"}
                </Button>
              ) : null}
            </div>

            {showDetail && errorCopy.detail ? (
              <p className="rounded-md bg-background/70 px-2 py-1.5 font-mono text-[11px] break-all whitespace-pre-wrap text-muted-foreground">
                {errorCopy.detail}
              </p>
            ) : null}
          </div>
        ) : null}

        <DocumentChips paths={docChips} onOpen={onOpenDocument} />
      </div>
    </div>
  );
});

/**
 * Folio chat column (design section 6): agent picker with real states,
 * local 20-chat history, streamed safe Markdown answers, quiet tool steps,
 * file-path chips, removable context/attachment chips, drag-and-drop, and
 * inline Folio notices while open.
 */
export function ChatPanel({ onClose }: ChatPanelProps) {
  const {
    agents,
    loadingAgents,
    refreshAgents,
    selectedAgentId,
    selectAgent,
    chats,
    activeChat,
    newChat,
    switchChat,
    deleteChat,
    clearAllChats,
    draft,
    setDraft,
    attachments,
    addAttachments,
    removeAttachment,
    openDocument,
    openDocumentIncluded,
    excludeOpenDocument,
    restoreOpenDocument,
    privacyNoticeSeen,
    isRunning,
    mascotState,
    focusComposerSeq,
    sendMessage,
    stopTurn,
    retryMessage,
  } = useChat();
  const { openDocument: openInPanel } = usePanel();
  const { view } = useNavigation();
  const { say, playSound } = useFolio();

  const panelRef = useRef<HTMLDivElement>(null);
  const scrollerRef = useRef<HTMLDivElement>(null);
  const contentRef = useRef<HTMLDivElement>(null);
  const textareaRef = useRef<HTMLTextAreaElement>(null);
  const isAtBottomRef = useRef(true);
  const [showJumpBottom, setShowJumpBottom] = useState(false);
  const [isDragging, setIsDragging] = useState(false);

  // Focus composer on open, new chat, or "Perguntar ao Folio".
  useEffect(() => {
    textareaRef.current?.focus({ preventScroll: true });
  }, [focusComposerSeq]);

  // Register the chat panel as a positioned native drop zone so drops onto
  // the chat attach files here instead of leaking to the page underneath.
  useEffect(() => {
    return registerDropZone({
      contains: (x, y) => {
        const rect = panelRef.current?.getBoundingClientRect();
        if (!rect) return false;
        return x >= rect.left && x <= rect.right && y >= rect.top && y <= rect.bottom;
      },
      onDragStateChange: (dragging) => setIsDragging(dragging),
      onDrop: (paths) => {
        playSound("drop");
        addAttachments(paths);
        textareaRef.current?.focus({ preventScroll: true });
      },
    });
  }, [addAttachments, playSound]);

  // Auto-resize composer textarea cleanly.
  const fitComposer = useCallback(() => {
    const el = textareaRef.current;
    if (!el) return;
    el.style.height = "auto";
    el.style.height = `${Math.min(el.scrollHeight, 144)}px`;
  }, []);
  useEffect(fitComposer, [draft, fitComposer]);

  // The column opens and resizes, which wraps the same text differently.
  useEffect(() => {
    const el = textareaRef.current;
    if (!el) return;
    let width = el.clientWidth;
    const observer = new ResizeObserver(() => {
      if (el.clientWidth === width) return;
      width = el.clientWidth;
      fitComposer();
    });
    observer.observe(el);
    return () => observer.disconnect();
  }, [fitComposer]);

  const scrollToBottom = useCallback((smooth = false) => {
    const el = scrollerRef.current;
    if (!el) return;
    el.scrollTo({ top: el.scrollHeight, behavior: smooth ? "smooth" : "auto" });
    isAtBottomRef.current = true;
    setShowJumpBottom(false);
  }, []);

  // Only the user's own move up stops the following: the answer growing does not.
  const lastScrollTopRef = useRef(0);
  const handleScroll = useCallback(() => {
    const el = scrollerRef.current;
    if (!el) return;
    const movedUp = el.scrollTop < lastScrollTopRef.current;
    lastScrollTopRef.current = el.scrollTop;
    const atBottom = el.scrollHeight - el.scrollTop - el.clientHeight <= 36;
    if (atBottom) isAtBottomRef.current = true;
    else if (movedUp) isAtBottomRef.current = false;
    setShowJumpBottom(!isAtBottomRef.current);
  }, []);

  const isEmpty = activeChat.messages.length === 0;

  // Follow the answer while the user is at the bottom. Watching the size covers
  // whatever makes it grow: text, steps, errors, or blocks measured late.
  useEffect(() => {
    const scroller = scrollerRef.current;
    const content = contentRef.current;
    if (!scroller || !content) return;
    const observer = new ResizeObserver(() => {
      if (isAtBottomRef.current) scrollToBottom(false);
    });
    observer.observe(content);
    observer.observe(scroller);
    return () => observer.disconnect();
  }, [isEmpty, scrollToBottom]);

  // Switching chats starts at the bottom of that conversation; a new one at the top.
  useEffect(() => {
    if (isEmpty) scrollerRef.current?.scrollTo({ top: 0 });
    else scrollToBottom(false);
  }, [activeChat.id, isEmpty, scrollToBottom]);

  const suggestions = useMemo(
    () => buildSuggestions(view, openDocumentIncluded ? openDocument : null),
    [openDocument, openDocumentIncluded, view],
  );

  const hasReadyAgent = useMemo(
    () => agents.some((a) => a.state === "ready" || a.state === "unknown"),
    [agents],
  );

  const handleSend = useCallback(
    async (text?: string) => {
      isAtBottomRef.current = true;
      await sendMessage(text);
    },
    [sendMessage],
  );

  const handleTextareaKeyDown = (e: KeyboardEvent<HTMLTextAreaElement>) => {
    if (e.key === "Enter" && !e.shiftKey && !e.nativeEvent.isComposing) {
      e.preventDefault();
      if (canSend) void handleSend();
    }
  };

  const handlePickFiles = async () => {
    playSound("click");
    try {
      const picked = await pickChatFiles();
      if (picked.length > 0) {
        addAttachments(picked);
        textareaRef.current?.focus({ preventScroll: true });
      }
    } catch (err) {
      say({
        tone: "error",
        text: "Não consegui abrir a janela de arquivos.",
        detail: err instanceof Error ? err.message : String(err),
      });
    }
  };

  // HTML5 drag-and-drop fallback (useful in browser tests & dragging paths).
  const handleHtmlDragOver = (e: DragEvent<HTMLDivElement>) => {
    e.preventDefault();
    setIsDragging(true);
  };

  const handleHtmlDragLeave = (e: DragEvent<HTMLDivElement>) => {
    if (!e.currentTarget.contains(e.relatedTarget as Node | null)) {
      setIsDragging(false);
    }
  };

  const handleHtmlDrop = (e: DragEvent<HTMLDivElement>) => {
    e.preventDefault();
    setIsDragging(false);
    const paths: string[] = [];
    for (const file of Array.from(e.dataTransfer.files)) {
      // A browser hides the real path: a bare name would point nowhere.
      const maybePath = (file as File & { path?: string }).path;
      if (maybePath) paths.push(maybePath);
    }
    if (paths.length === 0) {
      const text = e.dataTransfer.getData("text/plain")?.trim();
      if (text) paths.push(...text.split(/\r?\n/).filter(Boolean));
    }
    if (paths.length > 0) {
      playSound("drop");
      addAttachments(paths);
    }
  };

  const dedupedAttachments = useMemo(
    () =>
      attachments.filter(
        (path) => !(openDocumentIncluded && openDocument && openDocument.path === path),
      ),
    [attachments, openDocument, openDocumentIncluded],
  );

  // An agent that is not ready still answers: with what is missing and how to fix it.
  const canSend = !isRunning && draft.trim().length > 0 && Boolean(selectedAgentId);

  // Stable, so a streamed word redraws its own message and nothing else.
  const retryRef = useRef(retryMessage);
  retryRef.current = retryMessage;
  const handleOpenDocument = useCallback(
    (doc: { kind: "pdf" | "note"; path: string }) => {
      playSound("click");
      openInPanel(doc);
    },
    [openInPanel, playSound],
  );
  const handleSwitchAgent = useCallback(
    (id: AgentInfo["id"]) => {
      playSound("click");
      selectAgent(id);
      textareaRef.current?.focus({ preventScroll: true });
    },
    [playSound, selectAgent],
  );
  const handleRefreshAgents = useCallback(() => {
    playSound("click");
    void refreshAgents();
  }, [playSound, refreshAgents]);
  const handleRetry = useCallback(
    (messageId: string) => {
      playSound("click");
      isAtBottomRef.current = true;
      retryRef.current(messageId);
    },
    [playSound],
  );
  const lastAnswerId = activeChat.messages.filter((m) => m.role === "assistant").at(-1)?.id;

  return (
    <div
      ref={panelRef}
      tabIndex={-1}
      data-testid="chat-panel"
      onDragOver={handleHtmlDragOver}
      onDragLeave={handleHtmlDragLeave}
      onDrop={handleHtmlDrop}
      className={cn(
        "relative flex h-full flex-col bg-background outline-none",
        isDragging && "ring-2 ring-primary/60 ring-inset",
      )}
    >
      {/* Header */}
      <header className="flex h-13 shrink-0 items-center gap-1 border-b border-border/60 px-2.5">
        <Mascot size={24} expression={mascotState} animate={mascotState} />
        <AgentPicker
          agents={agents}
          loading={loadingAgents}
          selectedAgentId={selectedAgentId}
          onSelect={handleSwitchAgent}
          onRefresh={handleRefreshAgents}
          disabled={isRunning}
        />

        <div className="ml-auto flex shrink-0 items-center gap-0.5">
          <Tooltip>
            <TooltipTrigger asChild>
              <Button
                type="button"
                variant="ghost"
                size="icon-sm"
                data-testid="chat-new-button"
                disabled={isRunning}
                className="text-muted-foreground"
                aria-label="Nova conversa"
                onClick={() => {
                  playSound("click");
                  newChat();
                }}
              >
                <Plus className="size-4" />
              </Button>
            </TooltipTrigger>
            <TooltipContent side="bottom">Nova conversa</TooltipContent>
          </Tooltip>

          <HistoryMenu
            chats={chats}
            activeChatId={activeChat.id}
            onSwitch={(id) => {
              playSound("click");
              switchChat(id);
            }}
            onDelete={(id) => {
              playSound("click");
              deleteChat(id);
            }}
            onClearAll={() => {
              playSound("click");
              clearAllChats();
            }}
          />

          <AnimateIcon animateOnHover asChild>
            <Button
              type="button"
              variant="ghost"
              size="icon-sm"
              className="text-muted-foreground"
              aria-label="Fechar chat"
              title="Fechar chat (Esc)"
              onClick={onClose}
            >
              <X />
            </Button>
          </AnimateIcon>
        </div>
      </header>

      {/* Scrollable conversation area */}
      <div className="relative min-h-0 flex-1">
        <div
          ref={scrollerRef}
          onScroll={handleScroll}
          data-testid="chat-messages-scroll"
          className="h-full overflow-y-auto px-3.5 py-4"
        >
          {isEmpty ? (
            <div
              data-testid="chat-empty-state"
              className="mx-auto flex max-w-sm flex-col items-center pt-4 pb-6 text-center"
            >
              <Mascot size={46} expression={mascotState} />
              <h2 className="mt-3 font-heading text-lg font-semibold tracking-tight">
                Oi! Como posso ajudar?
              </h2>
              <p className="mt-1 text-xs text-pretty text-muted-foreground">
                Peça resumos, notas ou tarefas nos seus PDFs usando o agente instalado neste
                computador.
              </p>

              {!loadingAgents && agents.length > 0 && !hasReadyAgent ? (
                <div
                  data-testid="chat-no-agent-ready"
                  className="mt-4 w-full rounded-xl border border-warning/40 bg-warning/10 p-3 text-left text-xs"
                >
                  <p className="font-medium text-foreground">
                    Nenhum agente pronto para conversar ainda.
                  </p>
                  <p className="mt-1 text-muted-foreground">
                    Abra o seletor lá em cima para ver como instalar ou fazer login no Claude Code,
                    Codex ou Antigravity.
                  </p>
                  <Button
                    type="button"
                    size="xs"
                    variant="outline"
                    className="mt-2.5 bg-background/80"
                    onClick={() => void refreshAgents()}
                  >
                    <RefreshCw className="size-3" />
                    Verificar de novo
                  </Button>
                </div>
              ) : null}

              {/* Four contextual suggestions */}
              <div
                data-testid="chat-suggestions"
                className="mt-5 grid w-full grid-cols-1 gap-2 text-left"
              >
                {suggestions.map((item) => (
                  <button
                    key={item.label}
                    type="button"
                    disabled={isRunning}
                    onClick={() => {
                      playSound("click");
                      if (item.needsFile && attachments.length === 0) {
                        setDraft(item.prompt);
                        void handlePickFiles();
                      } else if (hasReadyAgent || agents.length === 0) {
                        void handleSend(item.prompt);
                      } else {
                        setDraft(item.prompt);
                        textareaRef.current?.focus();
                      }
                    }}
                    className="group flex flex-col gap-0.5 rounded-xl border border-border/80 bg-card px-3 py-2.5 text-left transition-colors hover:border-primary/40 hover:bg-primary/[0.04] focus-visible:ring-2 focus-visible:ring-ring"
                  >
                    <span className="text-xs font-medium text-foreground group-hover:text-primary">
                      {item.label}
                    </span>
                    <span className="line-clamp-1 text-[11px] text-muted-foreground">
                      {item.prompt}
                    </span>
                  </button>
                ))}
              </div>

              {/* One-time privacy note before the first message */}
              {!privacyNoticeSeen ? (
                <div
                  role="note"
                  data-testid="chat-privacy-note"
                  className="mt-4 flex items-start gap-2 rounded-xl border border-border/70 bg-muted/45 px-3 py-2.5 text-left text-[11px] leading-relaxed text-muted-foreground"
                >
                  <Info className="mt-0.5 size-3.5 shrink-0 text-primary" aria-hidden="true" />
                  <p>
                    O texto e os arquivos que você enviar vão para o provedor do agente escolhido.
                    O Folio nunca lê nem guarda suas credenciais.
                  </p>
                </div>
              ) : null}
            </div>
          ) : (
            <div ref={contentRef} className="flex flex-col gap-3" role="log" aria-label="Conversa" aria-busy={isRunning}>
              {activeChat.messages.map((msg) => (
                <MessageRow
                  key={msg.id}
                  message={msg}
                  agents={agents}
                  canRetry={!isRunning && msg.id === lastAnswerId}
                  onOpenDocument={handleOpenDocument}
                  onSwitchAgent={handleSwitchAgent}
                  onRefreshAgents={handleRefreshAgents}
                  onRetry={handleRetry}
                />
              ))}
            </div>
          )}
        </div>

        {/* Jump to bottom button when user scrolled up during a long or streaming answer */}
        {showJumpBottom && !isEmpty ? (
          <Button
            type="button"
            size="xs"
            variant="secondary"
            data-testid="chat-jump-bottom"
            onClick={() => scrollToBottom(true)}
            className="absolute right-3 bottom-3 z-10 rounded-full border shadow-md"
          >
            <ArrowDown className="size-3.5" />
            Ir para o final
          </Button>
        ) : null}
      </div>

      {/* Inline Folio feed while chat is open so notices & live jobs show where the user looks */}
      <FolioFeed variant="inline" />

      {/* Drag overlay */}
      {isDragging ? (
        <div className="pointer-events-none absolute inset-2 z-20 grid place-items-center rounded-xl border-2 border-dashed border-primary bg-background/85">
          <p className="font-heading text-base font-medium">Solte aqui para anexar ao chat</p>
        </div>
      ) : null}

      {/* Composer */}
      <div className="shrink-0 border-t border-border/60 bg-background px-3 pt-2.5 pb-3">
        {/* Shared files & open document chips */}
        {openDocument || dedupedAttachments.length > 0 ? (
          <div
            data-testid="chat-context-chips"
            className="mb-2 flex flex-wrap items-center gap-1.5"
            aria-label="Arquivos compartilhados neste envio"
          >
            {openDocument && openDocumentIncluded ? (
              <span
                data-testid="chip-open-doc"
                title={openDocument.path}
                className="inline-flex max-w-full items-center gap-1 rounded-full border border-primary/35 bg-primary/[0.08] py-0.5 pr-1 pl-2 text-[11px] font-medium text-foreground"
              >
                {openDocument.kind === "pdf" ? (
                  <FileText className="size-3 shrink-0 text-primary" aria-hidden="true" />
                ) : (
                  <BookOpen className="size-3 shrink-0 text-primary" aria-hidden="true" />
                )}
                <span className="max-w-44 truncate">
                  {basenameOfPath(openDocument.path)}
                  {openDocument.kind === "pdf" && openDocument.page
                    ? ` (p. ${openDocument.page})`
                    : ""}
                </span>
                <button
                  type="button"
                  aria-label={`Remover ${basenameOfPath(openDocument.path)} do contexto`}
                  onClick={excludeOpenDocument}
                  className="grid size-4 place-items-center rounded-full text-muted-foreground hover:bg-foreground/10 hover:text-foreground"
                >
                  <XIcon className="size-2.5" />
                </button>
              </span>
            ) : openDocument && !openDocumentIncluded ? (
              <button
                type="button"
                data-testid="chip-restore-open-doc"
                onClick={restoreOpenDocument}
                className="inline-flex items-center gap-1 rounded-full border border-dashed border-border px-2 py-0.5 text-[11px] text-muted-foreground transition-colors hover:border-primary/40 hover:text-foreground"
              >
                <Plus className="size-2.5" />
                Incluir {basenameOfPath(openDocument.path)}
              </button>
            ) : null}

            {dedupedAttachments.map((path) => {
              const name = basenameOfPath(path);
              const kind = documentKindForPath(path);
              return (
                <span
                  key={path}
                  data-testid="chip-attachment"
                  title={path}
                  className="inline-flex max-w-full items-center gap-1 rounded-full border border-border bg-muted/60 py-0.5 pr-1 pl-2 text-[11px] font-medium text-foreground"
                >
                  {kind === "note" ? (
                    <BookOpen className="size-3 shrink-0 text-muted-foreground" aria-hidden="true" />
                  ) : (
                    <FileText className="size-3 shrink-0 text-muted-foreground" aria-hidden="true" />
                  )}
                  <span className="max-w-44 truncate">{name}</span>
                  <button
                    type="button"
                    aria-label={`Remover anexo ${name}`}
                    onClick={() => removeAttachment(path)}
                    className="grid size-4 place-items-center rounded-full text-muted-foreground hover:bg-foreground/10 hover:text-foreground"
                  >
                    <XIcon className="size-2.5" />
                  </button>
                </span>
              );
            })}
          </div>
        ) : null}

        <div className="flex items-end gap-1.5 rounded-xl border border-input bg-card px-2 py-1.5 shadow-2xs focus-within:border-primary/50 focus-within:ring-2 focus-within:ring-ring/40">
          <Tooltip>
            <TooltipTrigger asChild>
              <Button
                type="button"
                variant="ghost"
                size="icon-sm"
                disabled={isRunning}
                data-testid="chat-attach-button"
                aria-label="Anexar arquivo"
                className="shrink-0 text-muted-foreground"
                onClick={() => void handlePickFiles()}
              >
                <Paperclip className="size-4" />
              </Button>
            </TooltipTrigger>
            <TooltipContent side="top">Anexar PDF ou nota</TooltipContent>
          </Tooltip>

          <textarea
            ref={textareaRef}
            rows={1}
            value={draft}
            data-testid="chat-composer-input"
            aria-label="Mensagem para o Folio"
            placeholder="Pergunte ao Folio…"
            onChange={(e) => setDraft(e.currentTarget.value)}
            onKeyDown={handleTextareaKeyDown}
            className="max-h-36 min-h-8 flex-1 resize-none bg-transparent py-1.5 text-sm leading-snug outline-none placeholder:text-muted-foreground"
          />

          {isRunning ? (
            <Button
              type="button"
              size="icon-sm"
              variant="destructive"
              data-testid="chat-stop-button"
              aria-label="Parar resposta"
              title="Parar resposta"
              className="shrink-0 rounded-lg"
              onClick={() => void stopTurn()}
            >
              <Square className="size-3.5 fill-current" />
            </Button>
          ) : (
            <Button
              type="button"
              size="icon-sm"
              disabled={!canSend}
              data-testid="chat-send-button"
              aria-label="Enviar mensagem"
              title="Enviar (Enter)"
              className="shrink-0 rounded-lg"
              onClick={() => void handleSend()}
            >
              <ArrowUp className="size-4" />
            </Button>
          )}
        </div>
        <p className="mt-1.5 px-1 text-[10px] text-muted-foreground">
          Enter envia · Shift+Enter quebra linha
        </p>
      </div>
    </div>
  );
}
