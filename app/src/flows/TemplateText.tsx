import { cn } from "@/lib/utils";
import { isKnownVariable, parseTemplate, variableLabel, type TemplateSyntax } from "./template-text";

export type StepTitle = (id: string) => string | undefined;

export const CHIP_CLASS =
  "mx-px inline-block max-w-full truncate rounded-md bg-primary/12 px-1.5 align-baseline text-[0.92em] font-medium text-foreground";
export const LOST_CHIP_CLASS = "bg-destructive/12 text-destructive";

/** Text as people read it: every piece of information in it is a chip. */
export function TemplateText({
  text,
  stepTitle,
  syntax,
}: {
  text: string;
  stepTitle?: StepTitle;
  syntax?: TemplateSyntax;
}) {
  return parseTemplate(text, syntax).map((segment, i) =>
    segment.type === "text" ? (
      segment.value
    ) : (
      <span key={i} className={cn(CHIP_CLASS, !isKnownVariable(segment.key, stepTitle, syntax) && LOST_CHIP_CLASS)}>
        {variableLabel(segment.key, stepTitle, syntax)}
      </span>
    ),
  );
}
