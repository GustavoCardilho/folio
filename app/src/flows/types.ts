/**
 * The contract with the app lives in `api.ts`; here are the limits of
 * `crates/folio-flow/src/model.rs` and the few shapes only the pages use.
 */
export type {
  DisabledReason,
  ErrorPolicy,
  Flow,
  FlowAnswer,
  FlowDetails,
  FlowEdge,
  FlowEvent,
  FlowNode,
  FlowProblem,
  FlowRun,
  FlowTemplate,
  ItemKind,
  ItemSummary,
  OutputProduces,
  OutputSchema,
  ParamSpec,
  PasswordKind,
  PauseRequest,
  RunStatus,
  StepRecord,
  StepSpec,
  StepStatus,
  WaitingRun,
} from "./api";
import type { FlowNode, FlowRun, StepSpec } from "./api";

export type StepGroup = StepSpec["group"];
export type Params = FlowNode["params"];
export type Position = FlowNode["position"];
/** What the canvas needs of a run, live or from the history. */
export type RunRecord = Omit<FlowRun, "trigger" | "answers"> & Partial<Pick<FlowRun, "trigger" | "answers">>;

/** One answer of "Decidir com IA". */
export interface Choice {
  id: string;
  label: string;
}

export const ERROR_OUTPUT = "error";
export const MAX_NODES = 100;
export const MAX_RETRIES = 3;
export const DEFAULT_MAX_AI_CALLS = 50;
export const MAX_AI_CALLS_CAP = 500;
export const MIN_PROTECT_PASSWORD_LEN = 4;
