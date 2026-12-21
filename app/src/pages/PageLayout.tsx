import type { ReactElement, ReactNode } from "react";
import { Effects } from "@animate-ui/react/primitives/effects/effect";

import { cn } from "@/lib/utils";

/**
 * The Notion-like frame every page shares: a centered column (~880px), a big
 * icon, a serif title and a one-line description. The header is there on
 * first paint (the app already fades the page in); the sections below it
 * come in one after the other.
 */
export function PageLayout({
  icon,
  title,
  description,
  children,
  className,
}: {
  icon: ReactNode;
  title: ReactNode;
  description?: ReactNode;
  /** Each child is one section, staggered in on arrival. */
  children: ReactElement | ReactElement[];
  className?: string;
}) {
  return (
    <div className={cn("mx-auto w-full max-w-[880px] px-8 pt-20 pb-24 sm:px-12", className)}>
      <header className="mb-10">
        <div className="mb-4 flex size-16 items-center justify-center text-5xl leading-none select-none">
          {icon}
        </div>
        <h1 className="font-heading text-4xl font-semibold tracking-tight text-balance">{title}</h1>
        {description ? (
          <p className="mt-2 max-w-prose text-base text-pretty text-muted-foreground">{description}</p>
        ) : null}
      </header>
      <Effects
        holdDelay={90}
        fade
        slide={{ direction: "up", offset: 12 }}
        blur={{ initialBlur: 4 }}
        className="flex flex-col gap-10"
      >
        {children}
      </Effects>
    </div>
  );
}

/** A titled group inside a page, like a Notion heading with a thin rule. */
export function PageSection({
  title,
  description,
  children,
  className,
}: {
  title: string;
  description?: ReactNode;
  children: ReactNode;
  className?: string;
}) {
  return (
    <section className={className}>
      <div className="mb-3 border-b pb-2">
        <h2 className="text-sm font-semibold text-foreground">{title}</h2>
        {description ? <p className="mt-0.5 text-sm text-muted-foreground">{description}</p> : null}
      </div>
      {children}
    </section>
  );
}

/** One "property" row: a muted label on the left, its control on the right. */
export function PropertyRow({
  label,
  hint,
  children,
}: {
  label: ReactNode;
  hint?: ReactNode;
  children: ReactNode;
}) {
  return (
    <div className="-mx-2 flex flex-col gap-2 rounded-lg px-2 py-2.5 transition-colors hover:bg-muted/50 sm:flex-row sm:items-center sm:gap-6">
      <div className="min-w-0 sm:w-48 sm:shrink-0">
        <div className="text-sm text-muted-foreground">{label}</div>
        {hint ? <div className="mt-0.5 text-xs text-muted-foreground/80">{hint}</div> : null}
      </div>
      <div className="flex min-w-0 flex-1 items-center gap-3">{children}</div>
    </div>
  );
}
