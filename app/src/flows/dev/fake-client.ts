import type { FlowCommandError } from "../api";
import type { FlowsClient } from "../client";
import { choicesOf, indexCatalogue, incomingKinds, outputPorts, readingOrder, uniqueId } from "../graph";
import { applyEvent, type RunMap } from "../runs";
import type {
  Flow,
  FlowDetails,
  FlowNode,
  FlowEvent,
  FlowTemplate,
  ItemSummary,
  FlowAnswer,
  StepSpec,
  FlowRun,
  FlowProblem,
  WaitingRun,
} from "../types";
import { VARIABLE_WORDS } from "../wording";
import catalogueJson from "./catalogue.json";
import templatesJson from "./templates.json";

/**
 * Pretend flows for `bun run dev` in a browser: everything lives in memory and
 * runs only act. `?flows=empty` starts with none; `?flows=big` adds one of 60 steps.
 */
const steps = catalogueJson as unknown as StepSpec[];
const catalogue = indexCatalogue(steps);

function fail(code: string, problems?: FlowProblem[]): never {
  const error: FlowCommandError = { code, detail: null, problems };
  throw error;
}

/** Only the problems people meet most; the real ones come from Rust. */
export function fakeValidate(flow: Flow): FlowProblem[] {
  const problems: FlowProblem[] = [];
  const triggers = flow.nodes.filter((n) => catalogue.get(n.kind)?.group === "trigger");
  if (triggers.length === 0) problems.push({ code: "missing_trigger", field: "nodes" });
  for (const extra of triggers.slice(1)) problems.push({ code: "multiple_triggers", nodeId: extra.id });
  for (const node of flow.nodes) {
    const spec = catalogue.get(node.kind);
    if (!spec) {
      problems.push({ code: "unknown_step_kind", nodeId: node.id });
      continue;
    }
    if (spec.group !== "trigger" && !flow.edges.some((e) => e.to === node.id)) {
      problems.push({ code: "unreachable_node", nodeId: node.id });
    }
    for (const param of spec.params) {
      const shown = !param.visibleWhen || node.params[param.visibleWhen.param] === param.visibleWhen.equals;
      const needed = param.required || param.visibleWhen;
      const value = node.params[param.name];
      if (shown && needed && (value === undefined || value === "")) {
        problems.push({ code: "missing_required_param", nodeId: node.id, field: param.name });
      }
      if (param.kind === "page_ranges" && typeof value === "string" && value && !/^[\d\s,-]+$/.test(value)) {
        problems.push({ code: "invalid_page_ranges", nodeId: node.id, field: param.name });
      }
      if (param.kind === "choice_list" && choicesOf(node.params).some((c) => !c.label.trim())) {
        problems.push({ code: "invalid_choices", nodeId: node.id, field: param.name });
      }
    }
  }
  return problems;
}

export function bigFlow(count = 60): Flow {
  const kinds = ["pdf.rotate", "pdf.watermark", "logic.if", "pdf.number_pages", "ai.decide", "pdf.extract_pages"];
  const node = (id: string, kind: string, x: number, y: number): FlowNode => ({
    id,
    kind,
    params: Object.fromEntries(
      catalogue.get(kind)!.params.filter((p) => p.default !== null).map((p) => [p.name, p.default]),
    ),
    position: { x, y },
    onError: "stop",
    retries: 0,
    keep: false,
  });
  const nodes = [node("inicio", "trigger.manual", 0, 0)];
  const edges: Flow["edges"] = [];
  for (let i = 1; i < count; i += 1) {
    const kind = kinds[i % kinds.length];
    const row = i % 5;
    const next = node(`p${i}`, kind, 308 * (Math.floor((i - 1) / 5) + 1), row * 220 - 440);
    if (kind === "pdf.watermark") next.params.text = "RASCUNHO";
    if (kind === "logic.if") next.params.value = "fatura";
    if (kind === "ai.decide") {
      next.params = { question: "É urgente?", choices: [{ id: "sim", label: "Sim" }, { id: "nao", label: "Não" }], agent: "default" };
    }
    nodes.push(next);
    const from = i <= 5 ? nodes[0] : nodes[i - 5];
    edges.push({ from: from.id, output: outputPorts(catalogue, from)[0].id, to: next.id });
  }
  return { v: 1, id: "grande", name: "Fluxo com muitos passos", enabled: false, createdBy: "user", nodes, edges };
}

export function createFakeClient(speed = 700): FlowsClient {
  const templates = templatesJson as unknown as FlowTemplate[];
  const flows = new Map<string, Flow>();
  const history = new Map<string, FlowRun[]>();
  const handlers = new Set<(event: FlowEvent) => void>();
  const pauses = new Map<string, { run: WaitingRun; resolve: (answer: FlowAnswer | null) => void }>();
  const cancelled = new Set<string>();
  let live: RunMap = {};
  let seq = 0;

  const emit = (event: FlowEvent) => {
    live = applyEvent(live, event);
    for (const handler of [...handlers]) handler(event);
  };
  const changed = (id: string, change: "added" | "saved" | "enabled" | "disabled" | "removed") =>
    emit({ type: "flows_changed", flow_id: id, change, created_by: flows.get(id)?.createdBy ?? null, own: true });
  const details = (flow: Flow): FlowDetails => {
    const last = history.get(flow.id)?.[0];
    return {
      flow: structuredClone(flow),
      problems: fakeValidate(flow),
      disabledReason: null,
      lastRun: last
        ? {
            runId: last.runId,
            status: last.status,
            startedAtMs: last.startedAtMs,
            finishedAtMs: last.finishedAtMs ?? null,
            error: last.error ?? null,
            savedFiles: last.savedFiles,
          }
        : null,
    };
  };
  const need = (id: string) => flows.get(id) ?? fail("not_found");
  const sleep = (ms: number) => new Promise((done) => setTimeout(done, ms));

  const wanted = typeof location === "undefined" ? "" : (new URLSearchParams(location.search).get("flows") ?? "");
  if (wanted !== "empty") {
    for (const [i, slug] of ["downloads-triage", "prepare-for-sharing", "split-large-pdfs"].entries()) {
      const flow = structuredClone(templates.find((t) => t.slug === slug)!.flow);
      flow.id = `exemplo-${i + 1}`;
      flow.enabled = i === 0;
      flows.set(flow.id, flow);
    }
    if (wanted === "big") flows.set("grande", bigFlow());
  }

  async function play(flow: Flow, runId: string, files: string[], test: boolean) {
    const base = { run_id: runId };
    const kinds = incomingKinds(catalogue, flow);
    const start = files.length > 0 ? files : ["artigo.pdf", "relatório anual.pdf", "fatura de dezembro.pdf"];
    const out = new Map<string, ItemSummary[]>();
    const saved: string[] = [];
    let failed: string | null = null;
    emit({ type: "run_queued", ...base, flow_id: flow.id, name: flow.name, trigger: { kind: "manual", files }, test });
    await sleep(speed / 2);
    emit({ type: "run_started", ...base, flow_id: flow.id, at_ms: Date.now() });
    for (const node of flow.nodes) emit({ type: "step_waiting", ...base, node_id: node.id });

    for (const node of readingOrder(catalogue, flow)) {
      if (cancelled.has(runId) || failed) break;
      const spec = catalogue.get(node.kind)!;
      const inputs =
        spec.group === "trigger"
          ? start.map((file): ItemSummary => ({ name: file.split(/[\\/]/).at(-1)!, kind: "pdf", file, source: file }))
          : flow.edges.filter((e) => e.to === node.id).flatMap((e) => out.get(`${e.from}:${e.output}`) ?? []);
      const step = { ...base, node_id: node.id };
      if (inputs.length === 0) {
        emit({ type: "step_skipped", ...step });
        continue;
      }
      const ports = outputPorts(catalogue, node, kinds.get(node.id));
      const outputs: Record<string, ItemSummary[]> = Object.fromEntries(ports.map((p) => [p.id, []]));
      if (spec.canPause) {
        const file = inputs[0].file ?? null;
        const request =
          node.kind === "logic.approval"
            ? ({ kind: "approval", pause_id: `p${(seq += 1)}`, ...step, message: String(node.params.message ?? "").replace("{{count}}", String(inputs.length)), items: inputs } as const)
            : ({ kind: "password", pause_id: `p${(seq += 1)}`, ...step, password_kind: spec.requiresPassword!, file } as const);
        const { kind: _, ...asked } = request;
        const run = { flowId: flow.id, flowName: flow.name, test, request };
        const answer = await new Promise<FlowAnswer | null>((resolve) => {
          pauses.set(request.pause_id, { run, resolve });
          emit(
            request.kind === "approval"
              ? ({ type: "step_needs_approval", ...asked } as FlowEvent)
              : ({ type: "step_needs_password", ...asked } as FlowEvent),
          );
        });
        pauses.delete(request.pause_id);
        if (answer === null) break;
        if (answer.kind === "approval") {
          outputs[answer.approved ? "approved" : "rejected"] = inputs;
          emit({ type: "step_done", ...step, inputs, outputs, error_count: 0 });
          for (const [port, items] of Object.entries(outputs)) out.set(`${node.id}:${port}`, items);
          continue;
        }
        if (answer.password === null) {
          failed = "Você preferiu não dizer a senha.";
          emit({ type: "step_failed", ...step, error: failed });
          break;
        }
      }
      for (let done = 0; done < inputs.length; done += 1) {
        emit({ type: "step_running", ...step, done, total: inputs.length });
        await sleep(speed / inputs.length);
        if (cancelled.has(runId)) break;
      }
      if (cancelled.has(runId)) break;
      inputs.forEach((item, i) => {
        const port = ports[ports.length > 1 ? i % Math.min(2, ports.length) : 0];
        const kind = port.produces.includes(item.kind) ? item.kind : port.produces[0];
        const name = kind === item.kind ? item.name : item.name.replace(/\.\w+$/, kind === "note" ? ".md" : "");
        outputs[port.id].push({ ...item, kind, name, textPreview: kind === "pdf" ? undefined : "O estudo mostra que ler em papel ajuda a lembrar do que foi lido." });
      });
      if (node.kind.startsWith("output.save")) saved.push(...inputs.map((item) => `/home/ana/Folio/${item.name}`));
      if (node.kind === "output.notify") {
        emit({ type: "notify", ...step, flow_id: flow.id, message: `Terminei: ${inputs.length} arquivo(s).`, tone: "success" });
      }
      emit({ type: "step_done", ...step, inputs, outputs, error_count: 0 });
      for (const [port, items] of Object.entries(outputs)) out.set(`${node.id}:${port}`, items);
    }
    const status = cancelled.has(runId) ? "cancelled" : failed ? "failed" : "succeeded";
    emit({ type: "run_finished", ...base, flow_id: flow.id, status, at_ms: Date.now(), saved_files: saved, error: failed });
    if (!test) {
      const run: FlowRun = { ...live[runId].record, trigger: { kind: "manual", files }, answers: {} };
      history.set(flow.id, [run, ...(history.get(flow.id) ?? [])].slice(0, 20));
    }
  }

  const launch = (id: string, files: string[], test: boolean) => {
    const flow = structuredClone(need(id));
    const problems = fakeValidate(flow);
    if (problems.length > 0) fail("invalid_flow", problems);
    const runId = `r${(seq += 1)}`;
    void play(flow, runId, files, test);
    return runId;
  };

  return {
    catalogue: async () => ({ steps, variables: Object.keys(VARIABLE_WORDS) }),
    templates: async () => templates.map((t) => ({ slug: t.slug, flow: { ...structuredClone(t.flow), id: "" } })),
    list: async () => [...flows.values()].map(details),
    get: async (id) => details(need(id)),
    validate: async (flow) => fakeValidate(flow),
    save: async (input) => {
      const flow = structuredClone(input);
      const isNew = !flow.id;
      if (isNew) {
        flow.id = uniqueId(flow.name, flows.keys());
        flow.enabled = false;
      } else {
        await sleep(150);
        flow.enabled = need(flow.id).enabled && fakeValidate(flow).length === 0;
      }
      flows.set(flow.id, flow);
      changed(flow.id, isNew ? "added" : "saved");
      return details(flow);
    },
    remove: async (id) => {
      need(id);
      changed(id, "removed");
      flows.delete(id);
    },
    setEnabled: async (id, enabled) => {
      const flow = need(id);
      const problems = fakeValidate(flow);
      if (enabled && problems.length > 0) fail("invalid_flow", problems);
      flows.set(id, { ...flow, enabled });
      changed(id, enabled ? "enabled" : "disabled");
      return details(need(id));
    },
    run: async (id, files = []) => launch(id, files, false),
    test: async (id, files = []) => ({ runId: launch(id, files, true), folder: "/tmp/folio-flow-test" }),
    openTestFolder: async () => {},
    cancel: async (runId) => {
      cancelled.add(runId);
      for (const pause of [...pauses.values()]) if (pause.run.request.run_id === runId) pause.resolve(null);
      return true;
    },
    answer: async (_run, pauseId, answer) => {
      const pause = pauses.get(pauseId) ?? fail("not_waiting");
      if (answer.kind === "password" && answer.password !== null && answer.password.length < 4) fail("password_too_short");
      pause.resolve(answer);
    },
    waiting: async () => [...pauses.values()].map((p) => p.run),
    runs: async (id) => [
      ...Object.values(live)
        .filter((v) => v.record.flowId === id && !v.test && !v.record.finishedAtMs)
        .map((v) => ({ ...v.record, trigger: { kind: "manual" as const, files: [] }, answers: {} })),
      ...(history.get(id) ?? []),
    ],
    setDefaultAgent: async () => {},
    onEvent: async (handler) => {
      handlers.add(handler);
      return () => handlers.delete(handler);
    },
  };
}
