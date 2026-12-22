import { useCallback, useEffect, useMemo, useRef, useState } from "react";

import {
  flowList,
  flowTest,
  onFlowEvent,
  type FlowDetails,
  type FlowEvent,
} from "@/flows/api";
import { AGENT_WORDS, splitRules, type Rule, type RuleEntry } from "./rules";
import { followTest, refusalInWords, startTest, type TestRunState } from "./runs";

/** Events kept for a test whose first ones come before its id does. */
const KEPT_EVENTS = 100;

export interface RulesValue {
  /** `null` until the first answer. */
  rules: RuleEntry[] | null;
  /** Flows that do not fit in a sentence. */
  others: number;
  problem: { text: string; detail?: string } | null;
  reload: () => Promise<void>;
  /** Put what a command answered in the list at once. */
  replace: (details: FlowDetails) => void;
  /** Grows when a run of the flow starts or ends. */
  runVersion: (flowId: string) => number;
  tests: Readonly<Record<string, TestRunState>>;
  test: (rule: Rule, file: string | null) => Promise<void>;
  closeTest: (flowId: string) => void;
}

export function useRules(): RulesValue {
  const [flows, setFlows] = useState<FlowDetails[] | null>(null);
  const [problem, setProblem] = useState<RulesValue["problem"]>(null);
  const [versions, setVersions] = useState<Record<string, number>>({});
  const [tests, setTests] = useState<Record<string, TestRunState>>({});
  const agentNames = useRef<Record<string, string>>({});
  const recent = useRef<FlowEvent[]>([]);

  const latest = useRef(0);
  const reload = useCallback(async () => {
    const request = ++latest.current;
    try {
      const list = await flowList();
      if (request !== latest.current) return;
      setFlows(list);
      setProblem(null);
    } catch (error) {
      if (request === latest.current) setProblem(refusalInWords(error));
    }
  }, []);

  const replace = useCallback((details: FlowDetails) => {
    // An older list still on its way would undo this.
    latest.current += 1;
    setFlows((prev) => {
      const list = prev ?? [];
      return list.some((f) => f.flow.id === details.flow.id)
        ? list.map((f) => (f.flow.id === details.flow.id ? details : f))
        : [...list, details];
    });
  }, []);

  useEffect(() => {
    let unlisten: (() => void) | undefined;
    let cancelled = false;
    const handle = (event: FlowEvent) => {
      recent.current = [...recent.current, event].slice(-KEPT_EVENTS);
      setTests((prev) => {
        let next = prev;
        for (const [flowId, state] of Object.entries(prev)) {
          const followed = followTest(state, event, agentNames.current[flowId]);
          if (followed !== state) next = { ...next, [flowId]: followed };
        }
        return next;
      });
      if (event.type === "run_started" || event.type === "run_finished") {
        setVersions((prev) => ({ ...prev, [event.flow_id]: (prev[event.flow_id] ?? 0) + 1 }));
      }
      if (event.type === "flows_changed" || event.type === "flow_disabled") void reload();
    };
    onFlowEvent(handle)
      .then((fn) => (cancelled ? fn() : (unlisten = fn)))
      .catch(() => {});
    void reload();
    return () => {
      cancelled = true;
      unlisten?.();
    };
  }, [reload]);

  const test = useCallback(async (rule: Rule, file: string | null) => {
    const agent = rule.agent === "default" ? "O agente" : AGENT_WORDS[rule.agent];
    agentNames.current[rule.id] = agent;
    const started = startTest(await flowTest(rule.id, file ? [file] : []), file);
    const caughtUp = recent.current.reduce((state, event) => followTest(state, event, agent), started);
    setTests((prev) => ({ ...prev, [rule.id]: caughtUp }));
  }, []);

  const closeTest = useCallback((flowId: string) => {
    setTests(({ [flowId]: _closed, ...rest }) => rest);
  }, []);

  const split = useMemo(() => (flows ? splitRules(flows) : null), [flows]);
  const runVersion = useCallback((flowId: string) => versions[flowId] ?? 0, [versions]);

  return useMemo(
    () => ({
      rules: split?.rules ?? null,
      others: split?.others ?? 0,
      problem,
      reload,
      replace,
      runVersion,
      tests,
      test,
      closeTest,
    }),
    [split, problem, reload, replace, runVersion, tests, test, closeTest],
  );
}
