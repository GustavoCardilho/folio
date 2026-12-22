import { describe, expect, test } from "bun:test";

import type { AgentId, AgentInfo, AgentState } from "@/folio/agent-api";
import { canBeDefault, defaultAgent, describeAgent, flowDefaultAgent } from "./agents";

const agent = (id: AgentId, state: AgentState, patch: Partial<AgentInfo> = {}): AgentInfo => ({
  id,
  name: id,
  state,
  version: null,
  path: null,
  loginCommand: `${id} login`,
  installHint: `npm i -g ${id}`,
  reason: null,
  ...patch,
});

describe("each state says what to do", () => {
  test("signing in and installing come with something to copy or open", () => {
    expect(describeAgent(agent("codex", "signed_out")).help?.command).toBe("codex login");
    expect(describeAgent(agent("codex", "not_installed")).help?.command).toBe("npm i -g codex");
    const site = describeAgent(agent("claude", "not_installed", { installHint: "https://claude.ai/code" }));
    expect(site.help).toMatchObject({ link: "https://claude.ai/code" });
    expect(site.help?.command).toBeUndefined();
  });

  test("unsupported gives its reason, and ready needs nothing", () => {
    expect(describeAgent(agent("agy", "unsupported", { reason: "not verified on Windows" })).text).toContain("No Windows");
    expect(describeAgent(agent("claude", "ready")).help).toBeNull();
  });

  test("only ready is green", () => {
    const states: AgentState[] = ["ready", "signed_out", "not_installed", "unsupported", "unknown"];
    expect(states.filter((s) => describeAgent(agent("claude", s)).tone === "ready")).toEqual(["ready"]);
    expect(states.filter((state) => canBeDefault({ state }))).toEqual(["ready", "unknown"]);
  });
});

test("the default is the chosen one while it works, then the first ready", () => {
  const agents = [agent("claude", "ready"), agent("codex", "ready"), agent("agy", "signed_out")];
  expect(defaultAgent(agents, "codex")).toBe("codex");
  expect(defaultAgent(agents, null)).toBe("claude");
  expect(defaultAgent(agents, "agy")).toBe("claude");
  expect(defaultAgent([agent("agy", "signed_out")], "agy")).toBeNull();
  expect(flowDefaultAgent([], "codex")).toBe("codex");
  expect(flowDefaultAgent(agents, "agy")).toBe("claude");
});
