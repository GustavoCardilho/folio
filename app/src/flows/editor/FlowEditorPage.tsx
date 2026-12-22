import "../flows.css";

import {
  useCallback,
  useEffect,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
  type PointerEvent as ReactPointerEvent,
} from "react";
import { createPortal } from "react-dom";
import {
  ArrowLeft,
  CircleAlert,
  CloudAlert,
  CloudCheck,
  FlaskConical,
  History as HistoryIcon,
  List,
  LoaderCircle,
  PanelLeft,
  Play,
  Redo2,
  Sparkles,
  Square,
  Undo2,
  WandSparkles,
  Workflow,
  X,
} from "lucide-react";

import { useNavigation, useNavigationGuard, useWorkInProgress } from "@/app/navigation";
import { Button } from "@/components/ui/button";
import { DropdownMenu, DropdownMenuContent, DropdownMenuItem, DropdownMenuTrigger } from "@/components/ui/dropdown-menu";
import { Popover, PopoverContent, PopoverTrigger } from "@/components/ui/popover";
import { Skeleton } from "@/components/ui/skeleton";
import { Switch } from "@/components/ui/switch";
import { useFolio } from "@/folio/folio";
import { cn } from "@/lib/utils";
import { useFlows, useRuns } from "../flows";
import * as graph from "../graph";
import { tidyPositions } from "../layout";
import { groupHue, stepIcon } from "../look";
import { RunDialog } from "../RunDialog";
import { isActive, relativeTime, runProgress, viewOfRecord, type RunView } from "../runs";
import type { FlowEdge, FlowProblem, FlowRun, StepSpec } from "../types";
import { problemText, refusalText, RUN_STATUS_WORDS, stepTitle, stepWords } from "../wording";
import { Canvas, type CanvasHandle } from "./Canvas";
import { EditorContext, edgeKey, type AddRequest, type EditorValue } from "./context";
import { Inspector } from "./Inspector";
import { ListView } from "./ListView";
import { RunSummary, StepRunDetails } from "./RunDetails";
import { StepPicker } from "./StepPicker";
import { useDraft, type Draft } from "./useDraft";

/** Under this, the drawing has no room and the list takes its place. */
const NARROW = 768;
/** From here on the list of steps stays open beside the drawing. */
const ROOMY = 1240;

/** Copied steps outlive the editor, to be pasted in another flow. */
let clipboard: graph.Clip | null = null;

export default function FlowEditorPage({ id }: { id: string }) {
  const { catalogue, loadError } = useFlows();
  const { navigate } = useNavigation();
  const draft = useDraft(id, catalogue);
  if (draft.status === "missing" || (loadError && draft.status === "loading")) {
    return (
      <div className="grid h-svh place-items-center p-8 text-center">
        <div>
          <p className="mb-4">{draft.status === "missing" ? draft.reason : loadError}</p>
          <Button onClick={() => navigate("flows")}>Voltar para Fluxos</Button>
        </div>
      </div>
    );
  }
  if (draft.status === "loading" || !catalogue) {
    return (
      <div className="flex h-svh flex-col gap-4 p-4 pl-14" aria-busy="true" aria-label="Abrindo o fluxo">
        <Skeleton className="h-8 w-64" />
        <Skeleton className="flex-1 rounded-2xl" />
      </div>
    );
  }
  return <Editor draft={draft} catalogue={catalogue} />;
}

function useWidth() {
  const ref = useRef<HTMLDivElement>(null);
  const [width, setWidth] = useState(0);
  useLayoutEffect(() => {
    if (!ref.current) return;
    setWidth(ref.current.clientWidth);
    const observer = new ResizeObserver(([entry]) => setWidth(entry.contentRect.width));
    observer.observe(ref.current);
    return () => observer.disconnect();
  }, []);
  return { ref, width };
}

function isTyping(target: EventTarget | null): boolean {
  return (
    target instanceof HTMLElement &&
    (target.isContentEditable || target.closest("input, textarea, select, [role=dialog], [role=menu], [role=combobox]") !== null)
  );
}

function Editor({ draft, catalogue }: { draft: Draft; catalogue: graph.Catalogue }) {
  const { flow, edit, problems } = draft;
  const { run: startRun, test, cancel, adoptRuns, withClient } = useFlows();
  const { runs, waiting } = useRuns();
  const { say } = useFolio();
  const { navigate } = useNavigation();
  const { ref: rootRef, width } = useWidth();
  const canvas = useRef<CanvasHandle>(null);
  const [wantsList, setWantsList] = useState(false);
  const [palette, setPalette] = useState<boolean | null>(null);
  const [selected, setSelected] = useState<ReadonlySet<string>>(new Set());
  const [selectedEdge, setSelectedEdge] = useState<string | null>(null);
  const [adding, setAdding] = useState<AddRequest | null>(null);
  const opener = useRef<HTMLElement | null>(null);
  const [dialog, setDialog] = useState<"run" | "test" | null>(null);
  const [shown, setShown] = useState<{ runId: string; stored?: RunView } | null>(null);
  const [testFolders, setTestFolders] = useState<Record<string, string>>({});
  const [history, setHistory] = useState<FlowRun[]>([]);
  const [drag, setDrag] = useState<{ spec: StepSpec; x: number; y: number } | null>(null);

  const narrow = width > 0 && width < NARROW;
  const list = narrow || wantsList;
  const run: RunView | null = shown ? (runs[shown.runId] ?? shown.stored ?? null) : null;

  useNavigationGuard(draft.saveState === "failed" || draft.conflict, {
    title: "Sair sem guardar?",
    description: "As últimas mudanças deste fluxo ainda não foram salvas e vão se perder.",
  });
  useWorkInProgress(draft.canUndo && draft.saveState !== "failed" && !draft.conflict);
  useEffect(() => {
    if (draft.saveState !== "pending" && draft.saveState !== "saving") return;
    const hold = (event: BeforeUnloadEvent) => {
      void draft.flush();
      event.preventDefault();
    };
    window.addEventListener("beforeunload", hold);
    return () => window.removeEventListener("beforeunload", hold);
  }, [draft]);

  // A run going on is what people come to see; the history comes along.
  const activeRun = Object.values(runs).find((r) => r.record.flowId === flow.id && (r.queued || isActive(r.record.status)));
  const activeId = activeRun?.record.runId;
  const seen = useRef<string | null>(null);
  useEffect(() => {
    if (!activeId || seen.current === activeId) return;
    seen.current = activeId;
    setShown({ runId: activeId });
  }, [activeId]);
  useEffect(() => {
    let gone = false;
    withClient((c) => c.runs(flow.id)).then(
      (found) => {
        if (gone) return;
        setHistory(found);
        adoptRuns(found.filter((r) => isActive(r.status)));
      },
      () => {},
    );
    return () => {
      gone = true;
    };
  }, [activeId, adoptRuns, flow.id, withClient]);

  const select = useCallback((ids: Iterable<string>) => {
    const next = new Set(ids);
    setSelected((old) => (old.size === next.size && [...next].every((id) => old.has(id)) ? old : next));
    if (next.size > 0) setSelectedEdge(null);
  }, []);

  const kinds = useMemo(() => graph.incomingKinds(catalogue, flow), [catalogue, flow]);
  const byNode = useMemo(() => {
    const map = new Map<string, FlowProblem[]>();
    for (const p of problems) if (p.nodeId) map.set(p.nodeId, [...(map.get(p.nodeId) ?? []), p]);
    return map;
  }, [problems]);
  const flowProblems = [...new Set(problems.filter((p) => !p.nodeId).map((p) => problemText(p.code)))];
  const titles = useMemo(() => new Map(flow.nodes.map((n) => [n.id, stepTitle(n)])), [flow.nodes]);
  const titleOf = useCallback((id: string) => titles.get(id), [titles]);
  const waitingHere = useMemo(
    () => new Map(waiting.filter((w) => w.request.run_id === shown?.runId).map((w) => [w.request.node_id, w])),
    [shown?.runId, waiting],
  );

  const flowRef = useRef(flow);
  flowRef.current = flow;
  /** Show what was just added, once it is drawn. */
  const [reveal, setReveal] = useState<string | null>(null);
  useEffect(() => {
    if (!reveal) return;
    const frame = requestAnimationFrame(() => {
      canvas.current?.reveal(reveal);
      setReveal(null);
    });
    return () => cancelAnimationFrame(frame);
  }, [reveal]);
  const added = useCallback(
    (result: graph.Added) => {
      edit(() => result.flow);
      select([result.id]);
      setReveal(result.id);
    },
    [edit, select],
  );
  const full = useCallback((): boolean => {
    if (!graph.isFull(flowRef.current)) return false;
    say({ tone: "warning", text: problemText("too_many_nodes"), pageOffer: true });
    return true;
  }, [say]);

  const pickAfter = (spec: StepSpec) => {
    if (!adding) return;
    const { from, output, before, position } = adding;
    setAdding(null);
    if (full()) return;
    if (before) added(graph.insertStep(catalogue, flow, spec, { from, output, to: before }));
    else if (position) {
      const loose = graph.addStep(catalogue, flow, spec, position);
      added({ id: loose.id, flow: graph.connect(loose.flow, { from, output, to: loose.id }) });
    } else added(graph.addStepAfter(catalogue, flow, spec, from, output));
  };
  const pickFromPalette = (spec: StepSpec) => {
    if (spec.group === "trigger") return added(graph.setStart(catalogue, flow, spec));
    if (full()) return;
    const source = graph.bestSource(catalogue, flow, spec, selected.size === 1 ? [...selected][0] : undefined);
    if (source) added(graph.addStepAfter(catalogue, flow, spec, source.from, source.output));
    else added(graph.addStep(catalogue, flow, spec, canvas.current?.center() ?? { x: 0, y: 0 }));
  };

  // Dragging by pointer: the system's own drag and drop belongs to files here.
  const suppressClick = useRef(false);
  const startDrag = (spec: StepSpec, down: ReactPointerEvent) => {
    if (down.button !== 0) return;
    const start = { x: down.clientX, y: down.clientY };
    let moved = false;
    suppressClick.current = false;
    const move = (e: PointerEvent) => {
      if (!moved && Math.hypot(e.clientX - start.x, e.clientY - start.y) < 6) return;
      moved = true;
      setDrag({ spec, x: e.clientX, y: e.clientY });
    };
    const end = (e: PointerEvent) => {
      window.removeEventListener("pointermove", move);
      window.removeEventListener("pointerup", end);
      window.removeEventListener("pointercancel", end);
      setDrag(null);
      if (!moved) return;
      suppressClick.current = true;
      window.setTimeout(() => (suppressClick.current = false), 0);
      const over = document.elementFromPoint(e.clientX, e.clientY);
      const place = over?.closest(".react-flow") ? canvas.current?.placeAt(e.clientX, e.clientY) : null;
      if (e.type === "pointercancel" || !place) return;
      const now = flowRef.current;
      if (spec.group === "trigger" && now.nodes.some((n) => graph.isTrigger(catalogue, n))) {
        added(graph.setStart(catalogue, now, spec));
        return;
      }
      if (!full()) added(graph.addStep(catalogue, now, spec, { x: place.x - 118, y: place.y - 46 }));
    };
    window.addEventListener("pointermove", move);
    window.addEventListener("pointerup", end);
    window.addEventListener("pointercancel", end);
  };

  const connect = useCallback(
    (edge: FlowEdge) => {
      const refusal = graph.refuseConnection(catalogue, flowRef.current, edge);
      if (refusal) say({ tone: "warning", text: refusalText(refusal, titles.get(edge.to)), pageOffer: true });
      else edit((f) => graph.connect(f, edge));
    },
    [catalogue, edit, say, titles],
  );
  const removeSteps = useCallback(
    (ids: readonly string[]) => {
      edit((f) => graph.removeSteps(catalogue, f, ids));
      select([]);
    },
    [catalogue, edit, select],
  );
  const paste = useCallback(
    (clip: graph.Clip | null) => {
      if (!clip?.nodes.length || full()) return;
      const pasted = graph.pasteSteps(flowRef.current, clip);
      edit(() => pasted.flow);
      select(pasted.ids);
      setReveal(pasted.ids[0]);
    },
    [edit, full, select],
  );
  const duplicateSteps = useCallback(
    (ids: readonly string[]) => paste(graph.copySteps(catalogue, flowRef.current, new Set(ids))),
    [catalogue, paste],
  );
  const tidy = () => {
    edit((f) => graph.moveSteps(f, tidyPositions(catalogue, f)));
    window.setTimeout(() => canvas.current?.fit(), 40);
  };

  const openAdd = useCallback((request: AddRequest) => {
    opener.current = document.activeElement instanceof HTMLElement ? document.activeElement : null;
    setAdding(request);
  }, []);
  const value = useMemo<EditorValue>(
    () => ({
      catalogue, flow, kinds, problems: byNode, edit, selected, select, selectedEdge, selectEdge: setSelectedEdge,
      openAdd, removeSteps, duplicateSteps, connect, run, waiting: waitingHere, stepTitle: titleOf,
    }),
    [byNode, catalogue, connect, duplicateSteps, edit, flow, kinds, openAdd, removeSteps, run, select, selected, selectedEdge, titleOf, waitingHere],
  );

  const onKeyDown = (event: KeyboardEvent) => {
    if (isTyping(event.target) || adding || dialog) return;
    const key = event.key.toLowerCase();
    if (event.key === "Escape") {
      if (selected.size > 0 || selectedEdge) {
        select([]);
        setSelectedEdge(null);
      } else if (run) setShown(null);
      return;
    }
    if (run) return;
    if (event.key === "Delete" || event.key === "Backspace") {
      const edge = flow.edges.find((e) => edgeKey(e) === selectedEdge);
      if (edge) {
        edit((f) => graph.disconnect(f, [edge]));
        setSelectedEdge(null);
      } else if (selected.size > 0) removeSteps([...selected]);
      else return;
    } else if (!(event.ctrlKey || event.metaKey) || event.altKey) return;
    else if (key === "z") (event.shiftKey ? draft.redo : draft.undo)();
    else if (key === "y") draft.redo();
    else if ((key === "c" || key === "x") && selected.size > 0 && !document.getSelection()?.toString()) {
      clipboard = graph.copySteps(catalogue, flow, selected);
      if (key === "x") removeSteps(clipboard.nodes.map((n) => n.id));
    } else if (key === "v") paste(clipboard);
    else if (key === "d") duplicateSteps([...selected]);
    else if (key === "a") select(flow.nodes.map((n) => n.id));
    else return;
    event.preventDefault();
  };
  const keyRef = useRef(onKeyDown);
  keyRef.current = onKeyDown;
  useEffect(() => {
    // The focus is often on the page itself after a click on the drawing.
    const handle = (event: KeyboardEvent) => {
      const inside = rootRef.current?.contains(event.target as globalThis.Node) || event.target === document.body;
      if (inside) keyRef.current(event);
    };
    window.addEventListener("keydown", handle);
    return () => window.removeEventListener("keydown", handle);
  }, [rootRef]);

  /** Runs work on what is saved, so save first; a broken flow says what is wrong. */
  const ask = async (mode: "run" | "test") => {
    if (problems.length > 0) {
      const first = problems.find((p) => p.nodeId);
      if (first?.nodeId) {
        select([first.nodeId]);
        setReveal(first.nodeId);
      }
      say({ tone: "warning", text: "Falta arrumar uma coisa antes. Marquei no fluxo para você.", pageOffer: true });
      return;
    }
    if (await draft.flush()) setDialog(mode);
  };
  const start = async (files: string[]) => {
    setSelected(new Set());
    if (dialog === "test") {
      const made = await test(flow.id, files);
      if (!made) return;
      setTestFolders((old) => ({ ...old, [made.runId]: made.folder }));
      setShown({ runId: made.runId });
    } else {
      const runId = await startRun(flow.id, files);
      if (runId) setShown({ runId });
    }
  };
  const toggle = async (on: boolean) => {
    if (on && problems.length > 0) return void ask("run");
    await draft.setEnabled(on);
  };

  const single = selected.size === 1 ? flow.nodes.find((n) => selected.has(n.id)) : undefined;
  const singleId = single?.id;
  const inspecting = !narrow && (selected.size > 0 || run !== null || width >= ROOMY);
  const wasInspecting = useRef(inspecting);
  useEffect(() => {
    // The column opens over the right side: keep the chosen step in sight.
    if (inspecting && !wasInspecting.current && singleId) setReveal(singleId);
    wasInspecting.current = inspecting;
  }, [inspecting, singleId]);

  // The question opens under its step: both have to be on screen.
  const askingId = [...waitingHere.keys()][0];
  useEffect(() => {
    if (!askingId) return;
    const timer = window.setTimeout(() => canvas.current?.reveal(askingId, { width: 288, height: 340 }), 120);
    return () => window.clearTimeout(timer);
  }, [askingId]);

  const paletteOpen = !list && !run && (palette ?? width >= ROOMY);
  const isReview = flow.createdBy === "chat" && !flow.enabled && history.length === 0 && !run;
  const adds = adding ? graph.stepsThatFit(catalogue, flow, adding.from, adding.output, adding.before) : [];
  const testing = run?.test ? testFolders[run.record.runId] ?? null : null;

  return (
    <EditorContext.Provider value={value}>
      <div ref={rootRef} className="flex h-svh flex-col overflow-hidden" data-testid="flow-editor">
        <header className="flex h-13 shrink-0 items-center gap-1.5 border-b pr-3 pl-12">
          <Button variant="ghost" size="icon" aria-label="Voltar para Fluxos" title="Voltar para Fluxos" onClick={() => navigate("flows")}>
            <ArrowLeft />
          </Button>
          <FlowName name={flow.name} onRename={(name) => edit((f) => ({ ...f, name }))} />
          <SaveMark draft={draft} compact={width < 1100} />
          <span className="flex-1" />
          <Button variant="ghost" size="icon" aria-label="Desfazer" title="Desfazer (Ctrl+Z)" disabled={!draft.canUndo || run !== null} onClick={draft.undo}>
            <Undo2 />
          </Button>
          <Button variant="ghost" size="icon" aria-label="Refazer" title="Refazer (Ctrl+Shift+Z)" disabled={!draft.canRedo || run !== null} onClick={draft.redo}>
            <Redo2 />
          </Button>
          {list ? null : (
            <Button variant="ghost" size={width < 1100 ? "icon" : "default"} aria-label="Arrumar" title="Arrumar os passos" disabled={run !== null} onClick={tidy}>
              <WandSparkles />
              {width < 1100 ? null : "Arrumar"}
            </Button>
          )}
          {narrow ? null : (
            <Button
              variant="ghost"
              size={width < 1100 ? "icon" : "default"}
              aria-label={wantsList ? "Ver como desenho" : "Ver como lista"}
              title={wantsList ? "Ver como desenho" : "Ver como lista"}
              onClick={() => setWantsList(!wantsList)}
            >
              {wantsList ? <Workflow /> : <List />}
              {width < 1100 ? null : wantsList ? "Desenho" : "Lista"}
            </Button>
          )}
          <RunsMenu
            runs={history}
            compact={width < 1100}
            onPick={(picked) => {
              select([]);
              setShown({ runId: picked.runId, stored: viewOfRecord(picked, flow.name) });
            }}
          />
          <Button variant="outline" size={width < 620 ? "icon" : "default"} aria-label="Testar" disabled={activeRun !== undefined} onClick={() => void ask("test")}>
            <FlaskConical /> {width < 620 ? null : "Testar"}
          </Button>
          <Button variant="outline" size={width < 900 ? "icon" : "default"} aria-label="Rodar agora" title="Rodar agora" disabled={activeRun !== undefined} onClick={() => void ask("run")}>
            <Play /> {width < 900 ? null : "Rodar"}
          </Button>
          <label className="ml-1.5 flex items-center gap-2 text-sm">
            <Switch checked={flow.enabled} onCheckedChange={(on) => void toggle(on)} aria-label={flow.enabled ? "Desligar o fluxo" : "Ligar o fluxo"} data-testid="flow-enabled" />
            {width < 700 ? null : <span className="w-16 text-muted-foreground">{flow.enabled ? "Ligado" : "Desligado"}</span>}
          </label>
        </header>

        {draft.conflict ? (
          <Strip icon={CircleAlert} text="Este fluxo mudou em outro lugar enquanto você editava. Com qual versão ficamos?">
            <Button size="sm" variant="outline" onClick={draft.keepMine}>Ficar com a minha</Button>
            <Button size="sm" onClick={draft.takeTheirs}>Usar a outra</Button>
          </Strip>
        ) : null}
        {isReview ? (
          <Strip icon={Sparkles} text="O Folio montou este fluxo para você. Revise e ligue.">
            <Button size="sm" onClick={() => void toggle(true)}>Ligar</Button>
          </Strip>
        ) : null}
        {run ? (
          <RunStrip view={run} total={flow.nodes.map((n) => n.id)} onStop={() => cancel(run.record.runId)} onClose={() => setShown(null)} />
        ) : null}

        <div className="relative flex min-h-0 flex-1">
          {paletteOpen ? (
            <aside
              aria-label="Passos para adicionar"
              className={cn("flex w-64 shrink-0 flex-col border-r bg-background", width < ROOMY && "absolute inset-y-0 left-0 z-20 shadow-lg")}
            >
              <div className="flex items-center justify-between px-3 pt-2.5">
                <h2 className="text-sm font-semibold">Passos</h2>
                <Button variant="ghost" size="icon-sm" aria-label="Fechar a lista de passos" onClick={() => setPalette(false)}>
                  <X />
                </Button>
              </div>
              <StepPicker
                className="flex-1"
                steps={[...catalogue.values()]}
                onDragStart={startDrag}
                onPick={(spec) => !suppressClick.current && pickFromPalette(spec)}
              />
            </aside>
          ) : null}
          {list ? <ListView inline={narrow} /> : <Canvas ref={canvas} showMap={width >= 900 && flow.nodes.length > 4} />}
          {!paletteOpen && !list && !run ? (
            <Button variant="outline" className="absolute top-3 left-3 z-10 bg-popover shadow-sm" onClick={() => setPalette(true)}>
              <PanelLeft /> Passos
            </Button>
          ) : null}
          {inspecting ? (
            <Inspector flowProblems={flowProblems}>
              {run ? single ? <StepRunDetails node={single} view={run} /> : <RunSummary view={run} testFolder={testing} /> : undefined}
            </Inspector>
          ) : null}
        </div>
        {narrow && flowProblems.length > 0 && !run ? <Strip icon={CircleAlert} text={flowProblems.join(" ")} /> : null}
      </div>

      <Popover open={adding !== null} onOpenChange={(open) => !open && setAdding(null)}>
        {/* On the body: the page's own transition would shift fixed places. */}
        {createPortal(
          <PopoverTrigger asChild>
            <span aria-hidden="true" className="pointer-events-none fixed size-px" style={{ left: adding?.at.x ?? 0, top: adding?.at.y ?? 0 }} />
          </PopoverTrigger>,
          document.body,
        )}
        <PopoverContent
          key={adding ? `${adding.from}|${adding.output}|${adding.before ?? ""}` : "none"}
          side="right"
          align="start"
          collisionPadding={12}
          aria-label="Escolher o próximo passo"
          className="flex h-96 max-h-(--radix-popover-content-available-height) w-72 flex-col overflow-hidden p-0"
          onCloseAutoFocus={(e) => {
            e.preventDefault();
            if (opener.current?.isConnected) opener.current.focus({ preventScroll: true });
          }}
        >
          <StepPicker autoFocus className="flex-1" steps={adds} onPick={pickAfter} />
        </PopoverContent>
      </Popover>
      {dialog ? <RunDialog mode={dialog} flow={flow} catalogue={catalogue} onClose={() => setDialog(null)} onStart={(files) => void start(files)} /> : null}
      {drag ? <Ghost {...drag} /> : null}
    </EditorContext.Provider>
  );
}

function Ghost({ spec, x, y }: { spec: StepSpec; x: number; y: number }) {
  const Icon = stepIcon(spec.kind);
  return createPortal(
    <div
      aria-hidden="true"
      className={cn("pointer-events-none fixed z-50 flex -translate-x-1/2 -translate-y-1/2 items-center gap-2 rounded-xl border bg-card px-3 py-2 text-sm font-medium shadow-lg", groupHue(spec.group))}
      style={{ left: x, top: y }}
    >
      <span className="flow-tint grid size-7 place-items-center rounded-lg">
        <Icon className="size-4" />
      </span>
      {stepWords(spec.kind).title}
    </div>,
    document.body,
  );
}

/** Never empty: an empty name goes back to the last one. */
function FlowName({ name, onRename }: { name: string; onRename: (name: string) => void }) {
  const [text, setText] = useState(name);
  useEffect(() => setText(name), [name]);
  return (
    <input
      aria-label="Nome do fluxo"
      value={text}
      maxLength={100}
      onChange={(e) => setText(e.currentTarget.value)}
      onBlur={() => {
        const next = text.trim();
        if (next && next !== name) onRename(next);
        else setText(name);
      }}
      onKeyDown={(e) => {
        if (e.key === "Enter") e.currentTarget.blur();
      }}
      className="h-8 max-w-80 min-w-20 flex-[0_1_auto] truncate rounded-lg border border-transparent bg-transparent px-2 text-sm font-semibold outline-none [field-sizing:content] hover:border-input focus-visible:border-ring focus-visible:ring-3 focus-visible:ring-ring/50"
    />
  );
}

function SaveMark({ draft, compact }: { draft: Draft; compact: boolean }) {
  const { saveState, saveError, conflict } = draft;
  if (conflict) return null;
  if (saveState === "failed") {
    return (
      <span role="alert" className="flex min-w-0 items-center gap-1.5 text-xs text-destructive" title={saveError ?? undefined}>
        <CloudAlert className="size-4 shrink-0" aria-hidden="true" />
        <span className={cn("truncate", compact && "sr-only")}>Não salvou</span>
        <Button size="xs" variant="outline" onClick={() => void draft.flush()}>
          Tentar de novo
        </Button>
      </span>
    );
  }
  const saved = saveState === "saved";
  return (
    <span role="status" className="flex shrink-0 items-center gap-1.5 text-xs text-muted-foreground" title={saved ? "Tudo salvo" : "Salvando"} data-testid="flow-save-state">
      {saved ? <CloudCheck className="size-4" aria-hidden="true" /> : <LoaderCircle className="size-4 motion-safe:animate-spin" aria-hidden="true" />}
      <span className={cn(compact && "sr-only")}>{saved ? "Salvo" : "Salvando…"}</span>
    </span>
  );
}

function Strip({ icon: Icon, text, children }: { icon: typeof CircleAlert; text: string; children?: React.ReactNode }) {
  return (
    <div role="status" className="flex shrink-0 flex-wrap items-center gap-x-3 gap-y-2 border-b bg-primary/[0.06] px-4 py-2 text-sm">
      <Icon className="size-4 shrink-0 text-primary" aria-hidden="true" />
      <span className="min-w-0 flex-1 text-pretty">{text}</span>
      {children}
    </div>
  );
}

function RunStrip({ view, total, onStop, onClose }: { view: RunView; total: string[]; onStop: () => void; onClose: () => void }) {
  const { record, queued, test } = view;
  const live = queued || isActive(record.status);
  const { done, total: all } = runProgress(record, total);
  const good = record.status === "succeeded";
  const text = queued
    ? "Na fila. Começa assim que o outro fluxo terminar."
    : record.status === "running"
      ? `Rodando: ${done} de ${all} passos`
      : record.status === "paused"
        ? "Esperando você para continuar"
        : `${test ? "Teste: " : ""}${RUN_STATUS_WORDS[record.status].toLowerCase()}, ${relativeTime(record.startedAtMs)}`;
  return (
    <div
      data-testid="flow-run-strip"
      data-run-status={record.status}
      className={cn(
        "flex shrink-0 items-center gap-3 border-b px-4 py-2 text-sm",
        live ? "bg-primary/[0.06]" : good ? "bg-success-surface text-success-foreground" : "bg-muted",
      )}
    >
      {live ? <span className="flow-pulse size-2.5 shrink-0 rounded-full bg-primary" aria-hidden="true" /> : null}
      <span role="status" className="min-w-0 flex-1 truncate first-letter:uppercase">{text}</span>
      {live ? (
        <Button size="sm" variant="outline" onClick={onStop}>
          <Square data-icon="inline-start" /> Parar
        </Button>
      ) : null}
      <Button size="sm" variant={live ? "ghost" : "outline"} onClick={onClose}>
        Voltar a editar
      </Button>
    </div>
  );
}

function RunsMenu({ runs, compact, onPick }: { runs: FlowRun[]; compact: boolean; onPick: (run: FlowRun) => void }) {
  return (
    <DropdownMenu>
      <DropdownMenuTrigger asChild>
        <Button variant="ghost" size={compact ? "icon" : "default"} aria-label="Rodadas" title="Rodadas anteriores">
          <HistoryIcon /> {compact ? null : "Rodadas"}
        </Button>
      </DropdownMenuTrigger>
      <DropdownMenuContent align="end" className="w-64">
        {runs.length === 0 ? (
          <p className="px-2 py-3 text-sm text-pretty text-muted-foreground">
            Este fluxo ainda não rodou. Use Testar para ver como fica, sem mexer nas suas pastas.
          </p>
        ) : null}
        {runs.map((run) => (
          <DropdownMenuItem key={run.runId} onSelect={() => onPick(run)}>
            <span
              aria-hidden="true"
              className={cn(
                "size-2 shrink-0 rounded-full",
                run.status === "succeeded" ? "bg-success" : isActive(run.status) ? "bg-primary" : run.status === "cancelled" ? "bg-muted-foreground/50" : "bg-destructive",
              )}
            />
            <span className="flex-1">{RUN_STATUS_WORDS[run.status]}</span>
            <span className="text-xs text-muted-foreground">{relativeTime(run.startedAtMs)}</span>
          </DropdownMenuItem>
        ))}
      </DropdownMenuContent>
    </DropdownMenu>
  );
}
