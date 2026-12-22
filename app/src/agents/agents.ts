import type { AgentId, AgentInfo, AgentState } from "@/folio/agent-api";
import { formatUnsupportedReason, selectDefaultAgent } from "@/folio/chat-logic";

export interface AgentHelp {
  /** What to do, before the command or link. */
  text: string;
  command?: string;
  link?: string;
}

export interface AgentWords {
  state: string;
  tone: "ready" | "attention" | "off";
  text: string;
  help: AgentHelp | null;
}

const STATE_WORDS: Record<AgentState, { state: string; tone: AgentWords["tone"] }> = {
  ready: { state: "Pronto", tone: "ready" },
  signed_out: { state: "Sem login", tone: "attention" },
  not_installed: { state: "Não instalado", tone: "off" },
  unsupported: { state: "Indisponível", tone: "off" },
  unknown: { state: "Não deu para confirmar", tone: "attention" },
};

const isLink = (text: string): boolean => /^https?:\/\//i.test(text.trim());

/** How an agent is, and what the user can do about it. */
export function describeAgent(agent: AgentInfo): AgentWords {
  const words = STATE_WORDS[agent.state];
  switch (agent.state) {
    case "ready":
      return { ...words, text: "Instalado e com login feito. É só pedir.", help: null };
    case "signed_out":
      return {
        ...words,
        text: "Está instalado, mas falta entrar na sua conta.",
        help: { text: "Rode no terminal e depois verifique de novo:", command: agent.loginCommand },
      };
    case "not_installed":
      return {
        ...words,
        text: "Não achei este agente neste computador.",
        help: isLink(agent.installHint)
          ? { text: "Baixe no site oficial e depois verifique de novo:", link: agent.installHint.trim() }
          : { text: "Rode no terminal e depois verifique de novo:", command: agent.installHint },
      };
    case "unsupported":
      return { ...words, text: formatUnsupportedReason(agent.reason), help: null };
    case "unknown":
      return {
        ...words,
        text: "Está instalado, mas não consegui saber se o login foi feito. Dá para usar mesmo assim.",
        help: { text: "Se ele não responder, entre de novo pelo terminal:", command: agent.loginCommand },
      };
  }
}

export const canBeDefault = (agent: Pick<AgentInfo, "state">): boolean =>
  agent.state === "ready" || agent.state === "unknown";

/** The agent new chats and rules use: the one the user chose, or the first ready. */
export function defaultAgent(agents: readonly AgentInfo[], preferred: AgentId | null): AgentId | null {
  const chosen = agents.find((agent) => agent.id === selectDefaultAgent(agents, preferred));
  return chosen && canBeDefault(chosen) ? chosen.id : null;
}

/**
 * What the flow engine is told. Before the agents were looked up only the
 * choice is known; `null` lets the engine find the first one ready.
 */
export function flowDefaultAgent(agents: readonly AgentInfo[], preferred: AgentId | null): AgentId | null {
  return agents.length === 0 ? preferred : defaultAgent(agents, preferred);
}
