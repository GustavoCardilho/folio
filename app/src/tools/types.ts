import type { ComponentType } from "react";
import type { IconProps } from "@animate-ui/react/icons";

/** An Animate UI icon component (accepts animateOnHover, animate, size…). */
// eslint-disable-next-line @typescript-eslint/no-explicit-any
export type AnimatedIcon = ComponentType<IconProps<any>>;

export type ToolStatus = "ready" | "soon";

export type ToolCategory = "convert" | "read" | "organize" | "edit" | "security" | "optimize";

/**
 * One entry in Folio's toolbox. Adding a tool is a new folder under
 * `src/tools/<id>/` plus one entry in `registry.tsx`.
 */
export interface ToolDefinition {
  id: string;
  name: string;
  /** One short line shown under the name. */
  tagline: string;
  category: ToolCategory;
  icon: AnimatedIcon;
  status: ToolStatus;
  /** Rendered when the tool is opened. Absent while `status` is "soon". */
  Page?: ComponentType;
}
