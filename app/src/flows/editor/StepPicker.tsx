import { useId, useMemo, useRef, useState, type PointerEvent as ReactPointerEvent } from "react";
import { Search } from "lucide-react";

import { cn } from "@/lib/utils";
import { groupHue, stepIcon } from "../look";
import { searchSteps } from "../search";
import type { StepGroup, StepSpec } from "../types";
import { GROUP_WORDS, stepWords } from "../wording";

const GROUPS: StepGroup[] = ["trigger", "pdf", "ai", "logic", "output"];

/** Search and choose a step with the keyboard, the mouse or, in the palette, by dragging. */
export function StepPicker({
  steps,
  onPick,
  onDragStart,
  autoFocus,
  className,
}: {
  steps: readonly StepSpec[];
  onPick: (spec: StepSpec) => void;
  onDragStart?: (spec: StepSpec, event: ReactPointerEvent) => void;
  autoFocus?: boolean;
  className?: string;
}) {
  const [query, setQuery] = useState("");
  const [active, setActive] = useState(0);
  const listId = useId();
  const listRef = useRef<HTMLDivElement>(null);
  const found = useMemo(() => {
    const hits = searchSteps(steps, query);
    return GROUPS.flatMap((group) => hits.filter((s) => s.group === group));
  }, [query, steps]);
  const current = Math.min(active, found.length - 1);

  const go = (index: number) => {
    const next = (index + found.length) % Math.max(1, found.length);
    setActive(next);
    listRef.current?.querySelector(`[data-index="${next}"]`)?.scrollIntoView({ block: "nearest" });
  };

  return (
    <div className={cn("flex min-h-0 flex-col", className)}>
      <div className="relative p-1.5">
        <Search className="pointer-events-none absolute top-1/2 left-4 size-3.5 -translate-y-1/2 text-muted-foreground" aria-hidden="true" />
        <input
          role="combobox"
          aria-label="Procurar um passo"
          aria-expanded="true"
          aria-controls={listId}
          aria-activedescendant={found[current] ? `${listId}-${current}` : undefined}
          aria-autocomplete="list"
          autoFocus={autoFocus}
          value={query}
          placeholder="Procurar um passo"
          onChange={(e) => {
            setQuery(e.currentTarget.value);
            setActive(0);
          }}
          onKeyDown={(e) => {
            if (e.key === "ArrowDown") go(current + 1);
            else if (e.key === "ArrowUp") go(current - 1);
            else if (e.key === "Enter" && !e.nativeEvent.isComposing && found[current]) onPick(found[current]);
            else return;
            e.preventDefault();
          }}
          className="h-8 w-full rounded-lg border border-input bg-transparent pr-2 pl-8 text-sm outline-none placeholder:text-muted-foreground focus-visible:border-ring focus-visible:ring-3 focus-visible:ring-ring/50 dark:bg-input/30"
        />
      </div>
      <div ref={listRef} id={listId} role="listbox" aria-label="Passos" className="min-h-0 flex-1 overflow-y-auto px-1.5 pb-1.5">
        {GROUPS.map((group) => {
          const inGroup = found.filter((s) => s.group === group);
          if (inGroup.length === 0) return null;
          return (
            <div key={group} role="group" aria-label={GROUP_WORDS[group].title} className={groupHue(group)}>
              <div className="px-1.5 pt-2 pb-1 text-xs font-medium text-muted-foreground" aria-hidden="true">
                {GROUP_WORDS[group].title}
              </div>
              {inGroup.map((spec) => {
                const index = found.indexOf(spec);
                const Icon = stepIcon(spec.kind);
                const words = stepWords(spec.kind);
                return (
                  <div
                    key={spec.kind}
                    id={`${listId}-${index}`}
                    data-index={index}
                    data-testid={`step-option-${spec.kind}`}
                    role="option"
                    aria-selected={index === current}
                    onPointerMove={() => index !== current && setActive(index)}
                    onPointerDown={(e) => onDragStart?.(spec, e)}
                    onClick={() => onPick(spec)}
                    className={cn(
                      "flex cursor-pointer items-center gap-2.5 rounded-lg px-1.5 py-1.5 select-none",
                      index === current && "bg-accent",
                    )}
                  >
                    <span className="flow-tint grid size-7 shrink-0 place-items-center rounded-lg">
                      <Icon className="size-4" aria-hidden="true" />
                    </span>
                    <span className="min-w-0">
                      <span className="block truncate text-sm leading-tight">{words.title}</span>
                      <span className="block truncate text-xs text-muted-foreground">{words.hint}</span>
                    </span>
                  </div>
                );
              })}
            </div>
          );
        })}
        {found.length === 0 ? (
          <p role="status" className="px-3 py-6 text-center text-sm text-muted-foreground">
            {steps.length === 0 ? "Nenhum passo cabe aqui." : "Não achei nenhum passo com esse nome."}
          </p>
        ) : null}
      </div>
    </div>
  );
}
