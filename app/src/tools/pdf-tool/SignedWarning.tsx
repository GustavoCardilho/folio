import { ShieldAlert } from "lucide-react";

import { cn } from "@/lib/utils";

export interface SignedWarningProps {
  className?: string;
}

/**
 * Inline warning shown before saving whenever `pdfInfo` detects a digital
 * signature on the input PDF.
 */
export function SignedWarning({ className }: SignedWarningProps) {
  return (
    <div
      role="note"
      data-testid="signed-pdf-warning"
      className={cn(
        "flex items-start gap-3 rounded-xl border border-warning/45 bg-warning/12 px-4 py-3 text-xs text-foreground",
        className,
      )}
    >
      <ShieldAlert className="mt-0.5 size-4 shrink-0 text-warning" aria-hidden="true" />
      <p className="text-pretty">
        <strong>Esse PDF tem assinatura digital.</strong> Ao salvar uma cópia alterada, a assinatura
        deixa de valer no arquivo novo — o original continua intacto.
      </p>
    </div>
  );
}
