import { Switch } from "@/components/ui/switch";
import { Tooltip, TooltipContent, TooltipTrigger } from "@/components/ui/tooltip";
import type { ConvertOptionsState } from "@/types";
import { copy } from "./copy";
import { useConverter } from "./converter";

const KEYS: (keyof ConvertOptionsState)[] = ["keepAlignment", "noImages", "overwrite"];

/** One compact row of switches, so the queue stays in view; hints live in tooltips. */
export function ConvertOptions() {
  const { options, setOption } = useConverter();
  return (
    <section aria-label={copy.optionsLabel} className="flex flex-wrap items-center gap-x-1 gap-y-1">
      <span className="mr-2 text-sm text-muted-foreground">{copy.optionsLabel}</span>
      {KEYS.map((key) => {
        const id = `opt-${key}`;
        return (
          <Tooltip key={key}>
            <TooltipTrigger asChild>
              <label
                htmlFor={id}
                className="flex cursor-pointer items-center gap-2 rounded-full px-2.5 py-1.5 text-sm transition-colors hover:bg-accent/70"
              >
                <Switch
                  id={id}
                  size="sm"
                  checked={options[key]}
                  onCheckedChange={(value) => setOption(key, value)}
                />
                {copy.options[key].label}
              </label>
            </TooltipTrigger>
            <TooltipContent>{copy.options[key].hint}</TooltipContent>
          </Tooltip>
        );
      })}
    </section>
  );
}
