import { createContext, useContext } from "react";

import type { Catalogue } from "../graph";
import type { RunView } from "../runs";
import type { Flow, FlowEdge, FlowProblem, ItemKind, WaitingRun } from "../types";
import type { Draft } from "./useDraft";

export interface AddRequest {
  from: string;
  output: string;
  /** Put the new step in the middle of this line. */
  before?: string;
  /** Screen position the list opens at. */
  at: { x: number; y: number };
  /** Place on the canvas, when a line was dropped on nothing. */
  position?: { x: number; y: number };
}

export interface EditorValue {
  catalogue: Catalogue;
  flow: Flow;
  kinds: ReadonlyMap<string, ItemKind[]>;
  problems: ReadonlyMap<string, FlowProblem[]>;
  edit: Draft["edit"];
  selected: ReadonlySet<string>;
  select: (ids: Iterable<string>) => void;
  selectedEdge: string | null;
  selectEdge: (key: string | null) => void;
  openAdd: (request: AddRequest) => void;
  removeSteps: (ids: readonly string[]) => void;
  duplicateSteps: (ids: readonly string[]) => void;
  /** Draw a line, or say why it cannot be. */
  connect: (edge: FlowEdge) => void;
  /** A run being shown: nothing can be edited meanwhile. */
  run: RunView | null;
  waiting: ReadonlyMap<string, WaitingRun>;
  stepTitle: (id: string) => string | undefined;
}

export const EditorContext = createContext<EditorValue | null>(null);

export function useEditor(): EditorValue {
  const ctx = useContext(EditorContext);
  if (!ctx) throw new Error("useEditor must be used inside the flow editor");
  return ctx;
}

export const edgeKey = ({ from, output, to }: FlowEdge): string => `${from}|${output}|${to}`;

/** Where a list opened from a button goes. */
export function besideElement(element: Element): { x: number; y: number } {
  const box = element.getBoundingClientRect();
  return { x: box.right + 6, y: box.top };
}
