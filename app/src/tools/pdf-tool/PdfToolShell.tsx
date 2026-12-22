import type { ReactNode } from "react";
import { AnimateIcon } from "@animate-ui/react/icons";

import { cn } from "@/lib/utils";
import type { AnimatedIcon } from "@/tools/types";

export type PdfToolLayout = "stack" | "split-preview" | "grid";

export interface PdfToolShellProps {
  icon: AnimatedIcon;
  title: string;
  description: string;
  /**
   * Layout width & arrangement:
   * - `stack`: single centered column (`max-w-3xl`) for protect/unlock
   * - `split-preview`: wide two-column workspace (`max-w-6xl`) for split, watermark, page numbers
   * - `grid`: wide full-canvas workspace (`max-w-6xl`) for rotate and organize
   */
  layout?: PdfToolLayout;
  /** File bar rendered above the workspace once a file is chosen. */
  fileBar?: ReactNode;
  /** Main body: empty drop zone, password prompt, options, or SuccessCard. */
  children: ReactNode;
  /** Optional preview/thumbnails column used when `layout === "split-preview"`. */
  preview?: ReactNode;
  /** Optional sticky/footer action area (destination, progress, primary button). */
  footer?: ReactNode;
  className?: string;
}

/**
 * Shared page shell for every single-PDF tool in Folio 0.5:
 * split, protect, unlock, and upcoming rotate, organize, watermark, page numbers.
 */
export function PdfToolShell({
  icon: Icon,
  title,
  description,
  layout = "stack",
  fileBar,
  children,
  preview,
  footer,
  className,
}: PdfToolShellProps) {
  const isWide = layout !== "stack";

  return (
    <div
      data-testid="pdf-tool-shell"
      data-layout={layout}
      className={cn(
        "mx-auto flex w-full flex-col gap-5 px-6 pt-12 pb-28 sm:gap-6 sm:px-10 sm:pt-14 sm:pb-32",
        isWide ? "max-w-6xl" : "max-w-3xl",
        className,
      )}
    >
      <header className="flex flex-col gap-3">
        <AnimateIcon animateOnHover asChild>
          <span className="grid size-14 place-items-center rounded-2xl bg-primary/10 text-primary">
            <Icon size={28} />
          </span>
        </AnimateIcon>
        <h1 className="font-heading text-4xl font-semibold tracking-tight">{title}</h1>
        <p className="max-w-2xl text-muted-foreground">{description}</p>
      </header>

      {fileBar}

      {layout === "split-preview" && preview ? (
        <div className="@container">
          <div className="grid grid-cols-1 items-start gap-6 @2xl:grid-cols-[minmax(320px,420px)_minmax(0,1fr)]">
            <div className="flex min-w-0 flex-col gap-5">{children}</div>
            <div className="flex min-w-0 flex-col gap-4">{preview}</div>
          </div>
        </div>
      ) : (
        <div className="flex flex-col gap-5">{children}</div>
      )}

      {footer}
    </div>
  );
}
