import { cn } from "@/lib/utils";

/**
 * Folio mark: a page with a folded corner. Placeholder geometry; the final
 * identity work replaces this SVG (keep the props).
 */
export function LogoMark({ className, size = 24 }: { className?: string; size?: number }) {
  return (
    <svg
      viewBox="0 0 32 32"
      width={size}
      height={size}
      className={cn("shrink-0", className)}
      aria-hidden="true"
    >
      <rect x="2" y="2" width="28" height="28" rx="8" fill="var(--primary)" />
      <path d="M11 9h7l5 5v9a1 1 0 0 1-1 1H11a1 1 0 0 1-1-1V10a1 1 0 0 1 1-1z" fill="white" />
      <path d="M18 9v5h5" fill="none" stroke="var(--primary)" strokeWidth="1.5" />
    </svg>
  );
}

export function Wordmark({ className }: { className?: string }) {
  return <span className={cn("font-heading text-lg font-semibold tracking-tight", className)}>Folio</span>;
}
