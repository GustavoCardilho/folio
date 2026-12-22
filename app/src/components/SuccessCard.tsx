import { useEffect, useRef, type ComponentType } from "react";
import { AnimateIcon } from "@animate-ui/react/icons";
import { motion } from "motion/react";
import {
  ease,
  spring,
  transition,
  useShouldReduceMotion,
  useTempoTransition,
} from "@animate-ui/react/utils/motion";
import { CircleAlert, TriangleAlert } from "lucide-react";

import { X } from "@/components/animate-ui/icons/x";
import { Button } from "@/components/ui/button";
import { cn } from "@/lib/utils";
import type { AnimatedIcon } from "@/tools/types";

export type SuccessCardTone = "success" | "partial" | "error";

export interface SuccessCardFact {
  label?: string;
  value: string;
  /** Optional tooltip for truncated paths. */
  title?: string;
}

export interface SuccessCardAction {
  label: string;
  onClick: () => void;
  icon?: AnimatedIcon | ComponentType<{ className?: string }>;
  disabled?: boolean;
}

export interface SuccessCardProps {
  /** Defaults to "success" (green). Never green for "partial" or "error". */
  tone?: SuccessCardTone;
  title: string;
  /** Optional subtitle (file name or concise error detail). */
  description?: string;
  /** Short facts about the result (files, pages, size, folder). */
  facts?: readonly (string | SuccessCardFact)[];
  /** One primary next step. */
  primaryAction?: SuccessCardAction;
  /** Up to three additional next steps. */
  secondaryActions?: readonly SuccessCardAction[];
  /** Optional close button (useful when sitting above a queue). */
  onDismiss?: () => void;
  /** Focus this card only when focus was on the button that started the job. */
  autoFocus?: boolean;
  className?: string;
}

/** Animated check mark drawn inside a calm green badge on mount. */
function AnimatedCheck() {
  const reduce = useShouldReduceMotion();
  const pop = useTempoTransition(spring.pop);

  return (
    <motion.span
      aria-hidden="true"
      className="grid size-10 shrink-0 place-items-center rounded-full bg-success/18 text-success-foreground ring-1 ring-success-border"
      initial={reduce ? { opacity: 0 } : { opacity: 0, scale: 0.7 }}
      animate={{ opacity: 1, scale: 1 }}
      transition={pop}
    >
      <svg
        viewBox="0 0 24 24"
        fill="none"
        stroke="currentColor"
        strokeWidth={2.5}
        strokeLinecap="round"
        strokeLinejoin="round"
        className="size-5"
      >
        <motion.path
          d="M5 12.5l4.2 4.2L19 7"
          initial={reduce ? { pathLength: 1 } : { pathLength: 0 }}
          animate={{ pathLength: 1 }}
          transition={
            reduce
              ? { duration: 0 }
              : { duration: 0.42, ease: ease.out, delay: 0.08 }
          }
        />
      </svg>
    </motion.span>
  );
}

function StatusBadge({ tone }: { tone: SuccessCardTone }) {
  if (tone === "success") return <AnimatedCheck />;
  if (tone === "partial") {
    return (
      <span
        aria-hidden="true"
        className="grid size-10 shrink-0 place-items-center rounded-full bg-warning/20 text-foreground ring-1 ring-warning/40"
      >
        <TriangleAlert className="size-5 text-warning" />
      </span>
    );
  }
  return (
    <span
      aria-hidden="true"
      className="grid size-10 shrink-0 place-items-center rounded-full bg-destructive/15 text-destructive ring-1 ring-destructive/30"
    >
      <CircleAlert className="size-5" />
    </span>
  );
}

function ActionButton({
  action,
  primary,
}: {
  action: SuccessCardAction;
  primary: boolean;
}) {
  const Icon = action.icon;
  return (
    <AnimateIcon animateOnHover asChild>
      <Button
        type="button"
        variant={primary ? "default" : "outline"}
        size="default"
        disabled={action.disabled}
        onClick={action.onClick}
        className={cn(
          !primary &&
            "bg-background/85 text-foreground hover:bg-background dark:bg-background/45 dark:hover:bg-background/70",
        )}
      >
        {Icon ? <Icon /> : null}
        {action.label}
      </Button>
    </AnimateIcon>
  );
}

const SURFACE_CLASS: Record<SuccessCardTone, string> = {
  success: "border-success-border bg-success-surface text-success-foreground",
  partial:
    "border-warning/40 bg-[color-mix(in_oklch,var(--warning)_11%,var(--background))] text-foreground",
  error: "border-destructive/35 bg-destructive/[0.07] text-foreground",
};

/**
 * Shared completion card shown at the end of a job: green on success, amber on
 * partial success with failures, destructive when nothing worked.
 */
export function SuccessCard({
  tone = "success",
  title,
  description,
  facts,
  primaryAction,
  secondaryActions,
  onDismiss,
  autoFocus = false,
  className,
}: SuccessCardProps) {
  const cardRef = useRef<HTMLElement>(null);
  const reduce = useShouldReduceMotion();
  const enter = useTempoTransition(spring.entrance);
  const fade = useTempoTransition(transition.fade);

  useEffect(() => {
    if (!autoFocus) return;
    cardRef.current?.focus({ preventScroll: true });
  }, [autoFocus]);

  const normalizedFacts: SuccessCardFact[] = (facts ?? [])
    .map((item) => (typeof item === "string" ? { value: item } : item))
    .filter((item) => item.value.trim().length > 0);

  const extraActions = (secondaryActions ?? []).slice(0, 4);
  const hasActions = Boolean(primaryAction || extraActions.length > 0);

  return (
    <motion.section
      ref={cardRef}
      role="status"
      aria-live="polite"
      aria-atomic="true"
      tabIndex={-1}
      data-testid="success-card"
      data-tone={tone}
      initial={reduce ? { opacity: 0 } : { opacity: 0, y: 10, scale: 0.99 }}
      animate={{ opacity: 1, y: 0, scale: 1, transition: { ...enter, opacity: fade } }}
      exit={{ opacity: 0, y: -6, transition: fade }}
      className={cn(
        "relative flex flex-col gap-4 rounded-2xl border p-5 shadow-xs outline-none focus-visible:ring-3 focus-visible:ring-ring/50 sm:p-6",
        SURFACE_CLASS[tone],
        className,
      )}
    >
      <div className="flex items-start gap-3.5">
        <StatusBadge tone={tone} />
        <div className="min-w-0 flex-1 pt-0.5">
          <h2 className="font-heading text-xl font-semibold tracking-tight text-balance">
            {title}
          </h2>
          {description ? (
            <p
              className={cn(
                "mt-1 text-sm text-pretty break-words",
                tone === "success" ? "text-success-foreground/90" : "text-muted-foreground",
              )}
            >
              {description}
            </p>
          ) : null}
        </div>
        {onDismiss ? (
          <AnimateIcon animateOnHover asChild>
            <Button
              type="button"
              variant="ghost"
              size="icon-xs"
              aria-label="Fechar resumo"
              onClick={onDismiss}
              className={cn(
                "shrink-0 rounded-full",
                tone === "success"
                  ? "text-success-foreground/75 hover:bg-success-foreground/10 hover:text-success-foreground"
                  : "text-muted-foreground hover:text-foreground",
              )}
            >
              <X />
            </Button>
          </AnimateIcon>
        ) : null}
      </div>

      {normalizedFacts.length > 0 ? (
        <dl
          className={cn(
            "flex flex-wrap items-center gap-x-2.5 gap-y-1.5 text-xs font-medium tabular-nums",
            tone === "success" ? "text-success-foreground/90" : "text-muted-foreground",
          )}
        >
          {normalizedFacts.map((fact, index) => (
            <div
              key={`${fact.label ?? "fact"}-${index}`}
              title={fact.title ?? fact.value}
              className={cn(
                "inline-flex max-w-full items-center gap-1 rounded-md border px-2 py-0.5",
                tone === "success"
                  ? "border-success-border/80 bg-background/55 dark:bg-background/25"
                  : "border-border/70 bg-background/60 dark:bg-background/30",
              )}
            >
              {fact.label ? <dt className="opacity-75">{fact.label}:</dt> : null}
              <dd className="truncate">{fact.value}</dd>
            </div>
          ))}
        </dl>
      ) : null}

      {hasActions ? (
        <div className="flex flex-wrap items-center gap-2 pt-0.5">
          {primaryAction ? <ActionButton action={primaryAction} primary /> : null}
          {extraActions.map((action) => (
            <ActionButton key={action.label} action={action} primary={false} />
          ))}
        </div>
      ) : null}
    </motion.section>
  );
}
