import {
  BellRing,
  CalendarClock,
  Combine,
  Copy,
  Droplets,
  FileOutput,
  FileQuestionMark,
  FileText,
  FolderInput,
  GitFork,
  Hand,
  Hash,
  Layers,
  Lock,
  LockOpen,
  MousePointerClick,
  NotebookPen,
  PanelRight,
  RotateCw,
  ScanText,
  Scissors,
  Sparkles,
  Split,
  Zap,
  type LucideIcon,
} from "lucide-react";

import type { StepGroup } from "./types";

const ICONS: Record<string, LucideIcon> = {
  "trigger.event": Zap,
  "trigger.folder": FolderInput,
  "trigger.daily": CalendarClock,
  "trigger.manual": MousePointerClick,
  "pdf.convert": FileText,
  "pdf.merge": Layers,
  "pdf.split": Scissors,
  "pdf.extract_pages": FileOutput,
  "pdf.rotate": RotateCw,
  "pdf.watermark": Droplets,
  "pdf.number_pages": Hash,
  "pdf.protect": Lock,
  "pdf.unlock": LockOpen,
  "pdf.extract_text": ScanText,
  "ai.ask": Sparkles,
  "ai.decide": GitFork,
  "logic.if": Split,
  "logic.merge_all": Combine,
  "logic.approval": Hand,
  "output.save_copy": Copy,
  "output.save_note": NotebookPen,
  "output.notify": BellRing,
  "output.open_panel": PanelRight,
};

export function stepIcon(kind: string): LucideIcon {
  return ICONS[kind] ?? FileQuestionMark;
}

/** One hue per group, defined in `flows.css` for both themes. */
export function groupHue(group: StepGroup | undefined): string {
  return `flow-hue-${group ?? "logic"}`;
}
