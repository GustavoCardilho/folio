import { useCallback, useEffect, useMemo, useRef, useState } from "react";

import { useFolio } from "@/folio/folio";
import { createAutosaver, type Autosaver, type SaveState } from "../autosave";
import { errorCode, errorText } from "../client";
import { useFlows } from "../flows";
import { moveSteps, type Catalogue } from "../graph";
import { record, redo, rewrite, startHistory, undo, type History } from "../history";
import { needsTidying, tidyPositions } from "../layout";
import type { Flow, FlowDetails, FlowProblem } from "../types";

const VALIDATE_MS = 200;

/** The part of a flow that edits change: on/off and who made it are not. */
const content = ({ name, outputFolder, maxAiCalls, nodes, edges }: Flow): string =>
  JSON.stringify([
    name,
    outputFolder,
    maxAiCalls,
    nodes.map((n) => [n.id, n.kind, n.name, Object.entries(n.params).sort(([a], [b]) => (a < b ? -1 : 1)), n.position.x, n.position.y, n.onError, n.retries, n.keep]),
    edges.map((e) => [e.from, e.output, e.to]),
  ]);

export interface Draft {
  flow: Flow;
  problems: FlowProblem[];
  saveState: SaveState;
  saveError: string | null;
  canUndo: boolean;
  canRedo: boolean;
  /** Changed elsewhere while there was unsaved work here. */
  conflict: boolean;
  /** `tag` joins small edits of one thing, such as typing, in one undo. */
  edit: (change: (flow: Flow) => Flow, tag?: string) => void;
  undo: () => void;
  redo: () => void;
  /** Save now. `false` when it could not be saved. */
  flush: () => Promise<boolean>;
  setEnabled: (enabled: boolean) => Promise<void>;
  keepMine: () => void;
  takeTheirs: () => void;
}

export type DraftState = { status: "loading" } | { status: "missing"; reason: string } | ({ status: "ready" } & Draft);

/** One flow being edited: its versions, its problems and saving by itself. */
export function useDraft(id: string, catalogue: Catalogue | null): DraftState {
  const { withClient, listen, setEnabled: enable } = useFlows();
  const { say } = useFolio();
  const [history, setHistory] = useState<History<Flow> | null>(null);
  const [missing, setMissing] = useState<string | null>(null);
  const [problems, setProblems] = useState<FlowProblem[]>([]);
  const [saveState, setSaveState] = useState<SaveState>("saved");
  const [saveError, setSaveError] = useState<string | null>(null);
  const [theirs, setTheirs] = useState<FlowDetails | null>(null);

  const historyRef = useRef(history);
  const savedRef = useRef("");
  const conflictRef = useRef(false);
  const commit = useCallback((next: History<Flow>) => {
    historyRef.current = next;
    setHistory(next);
  }, []);

  const saverRef = useRef<Autosaver<Flow> | null>(null);
  saverRef.current ??= createAutosaver<Flow>(
    async (flow) => {
      const wasOn = historyRef.current?.present.enabled ?? false;
      const details = await withClient((c) => c.save(flow));
      savedRef.current = content(flow);
      if (wasOn && !details.flow.enabled && historyRef.current) {
        commit(rewrite(historyRef.current, (f) => ({ ...f, enabled: false })));
        say({ tone: "warning", text: "Desliguei este fluxo: falta arrumar uma coisa. Ligue de novo quando terminar." });
      }
    },
    (state, error) => {
      setSaveState(state);
      setSaveError(state === "failed" ? errorText(error) : null);
    },
  );
  const saver = saverRef.current;

  useEffect(() => {
    if (!catalogue || historyRef.current) return;
    let gone = false;
    withClient((c) => c.get(id)).then(
      (details) => {
        if (gone) return;
        let { flow } = details;
        savedRef.current = content(flow);
        setProblems(details.problems);
        if (needsTidying(flow)) {
          flow = moveSteps(flow, tidyPositions(catalogue, flow));
          saver.change(flow);
        }
        commit(startHistory(flow));
      },
      (error) => !gone && setMissing(errorText(error)),
    );
    return () => {
      gone = true;
    };
  }, [catalogue, commit, id, saver, withClient]);

  const flow = history?.present;
  useEffect(() => {
    if (!flow) return;
    let gone = false;
    const timer = window.setTimeout(() => {
      withClient((c) => c.validate(flow)).then((found) => !gone && setProblems(found)).catch(() => {});
    }, VALIDATE_MS);
    return () => {
      gone = true;
      window.clearTimeout(timer);
    };
  }, [flow, withClient]);

  const adopt = useCallback(
    (details: FlowDetails) => {
      const now = historyRef.current;
      if (!now) return;
      saver.discard();
      conflictRef.current = false;
      savedRef.current = content(details.flow);
      setTheirs(null);
      // One more version, so undo can bring the old one back.
      const same = content(now.present) === savedRef.current;
      commit(rewrite(same ? now : record(now, details.flow), (f) => ({ ...f, enabled: details.flow.enabled })));
    },
    [commit, saver],
  );

  // The terminal and the chat can change this flow too.
  useEffect(
    () =>
      listen((event) => {
        const mine =
          (event.type === "flows_changed" && event.flow_id === id && !event.own) ||
          (event.type === "flows_changed" && event.flow_id === null) ||
          (event.type === "flow_disabled" && event.flow_id === id);
        if (!mine) return;
        void withClient((c) => c.get(id)).then(
          (details) => {
            const now = historyRef.current;
            if (!now) return;
            const changedThere = content(details.flow) !== savedRef.current;
            // While the user has not chosen, their version is still only here.
            const unsaved = conflictRef.current || saver.state !== "saved";
            if (changedThere && unsaved) {
              saver.discard();
              conflictRef.current = true;
              setTheirs(details);
              return;
            }
            if (changedThere) adopt(details);
            else commit(rewrite(now, (f) => ({ ...f, enabled: details.flow.enabled })));
          },
          (error) => {
            if (errorCode(error) !== "not_found") return;
            saver.discard();
            setMissing(errorText(error));
          },
        );
      }),
    [adopt, commit, id, listen, saver, withClient],
  );

  // Leaving saves what is left; if that fails, Folio says so.
  useEffect(
    () => () => {
      void saver.flush().then((ok) => {
        if (!ok) say({ tone: "error", text: "Não consegui guardar as últimas mudanças do fluxo." });
      });
    },
    [saver, say],
  );

  const actions = useMemo(() => {
    const move = (next: History<Flow>) => {
      const now = historyRef.current;
      if (!now || next === now) return;
      commit(next);
      if (next.present !== now.present && !conflictRef.current) saver.change(next.present);
    };
    return {
      edit: (change: (flow: Flow) => Flow, tag?: string) => {
        const now = historyRef.current;
        if (now) move(record(now, change(now.present), tag ?? null));
      },
      undo: () => historyRef.current && move(undo(historyRef.current)),
      redo: () => historyRef.current && move(redo(historyRef.current)),
      flush: () => saver.flush(),
      setEnabled: async (enabled: boolean) => {
        if (!(await saver.flush())) return;
        const details = await enable(id, enabled);
        if (details && historyRef.current) {
          commit(rewrite(historyRef.current, (f) => ({ ...f, enabled: details.flow.enabled })));
        }
      },
      keepMine: () => {
        conflictRef.current = false;
        setTheirs(null);
        if (historyRef.current) saver.change(historyRef.current.present);
      },
    };
  }, [commit, enable, id, saver]);

  if (missing) return { status: "missing", reason: missing };
  if (!history) return { status: "loading" };
  return {
    status: "ready",
    flow: history.present,
    problems,
    saveState,
    saveError,
    canUndo: history.past.length > 0,
    canRedo: history.future.length > 0,
    conflict: theirs !== null,
    ...actions,
    takeTheirs: () => theirs && adopt(theirs),
  };
}

