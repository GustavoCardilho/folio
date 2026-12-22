import { useEffect, useState } from "react";
import { FilePlus2, FileText, Play, X } from "lucide-react";

import { claimFileDrops } from "@/api";
import { Button } from "@/components/ui/button";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import { basenameOfPath, documentKindForPath } from "@/folio/chat-logic";
import { cn } from "@/lib/utils";
import type { Catalogue } from "./graph";
import { pickFlowFiles } from "./pick";
import type { Flow } from "./types";

/** What a run by hand needs: some flows start with nothing, others with PDFs. */
function wantedFiles(catalogue: Catalogue, flow: Flow): { kinds: "pdf" | "all"; required: boolean } {
  const start = flow.nodes.find((n) => catalogue.get(n.kind)?.group === "trigger");
  const next = flow.edges
    .filter((e) => e.from === start?.id)
    .flatMap((e) => flow.nodes.find((n) => n.id === e.to) ?? [])
    .map((n) => catalogue.get(n.kind)?.input.accepts ?? []);
  return {
    kinds: next.length > 0 && next.every((accepts) => !accepts.includes("note")) ? "pdf" : "all",
    required: next.some((accepts) => !accepts.includes("text")),
  };
}

/** Choose the files and start: for real, or as a test in a folder of its own. */
export function RunDialog({
  flow,
  catalogue,
  mode,
  onClose,
  onStart,
}: {
  flow: Flow;
  catalogue: Catalogue;
  mode: "run" | "test";
  onClose: () => void;
  onStart: (files: string[]) => void;
}) {
  const [files, setFiles] = useState<string[]>([]);
  const [dragging, setDragging] = useState(false);
  const { kinds, required } = wantedFiles(catalogue, flow);
  const add = (paths: string[]) => setFiles((old) => [...new Set([...old, ...paths])]);

  useEffect(
    () =>
      claimFileDrops({
        accepts: (path) => {
          const kind = documentKindForPath(path);
          return kind === "pdf" || (kinds === "all" && kind === "note");
        },
        onDragStateChange: setDragging,
        onDrop: (paths) => {
          setDragging(false);
          setFiles((old) => [...new Set([...old, ...paths])]);
        },
      }),
    [kinds],
  );

  return (
    <Dialog open onOpenChange={(open) => !open && onClose()}>
      <DialogContent>
        <DialogHeader>
          <DialogTitle>{mode === "test" ? "Testar o fluxo" : `Rodar ${flow.name}`}</DialogTitle>
          <DialogDescription>
            {mode === "test"
              ? "Os resultados vão para uma pasta separada, só para você ver como fica. Seus arquivos não mudam."
              : "Escolha os arquivos. Os originais não mudam."}
          </DialogDescription>
        </DialogHeader>
        {files.length > 0 ? (
          <ul className="flex max-h-48 flex-col gap-1 overflow-y-auto" aria-label="Arquivos escolhidos">
            {files.map((file) => (
              <li key={file} className="flex items-center gap-2 rounded-lg bg-muted/60 py-1 pr-1 pl-2.5 text-sm">
                <FileText className="size-4 shrink-0 text-muted-foreground" aria-hidden="true" />
                <span className="min-w-0 flex-1 truncate" title={file}>
                  {basenameOfPath(file)}
                </span>
                <Button
                  variant="ghost"
                  size="icon-xs"
                  aria-label={`Tirar ${basenameOfPath(file)}`}
                  onClick={() => setFiles((old) => old.filter((f) => f !== file))}
                >
                  <X />
                </Button>
              </li>
            ))}
          </ul>
        ) : null}
        <button
          type="button"
          onClick={() => void pickFlowFiles(kinds).then(add).catch(() => {})}
          className={cn(
            "flex items-center justify-center gap-2 rounded-xl border border-dashed px-4 py-5 text-sm text-muted-foreground transition-colors outline-none hover:bg-muted/50 focus-visible:ring-3 focus-visible:ring-ring/50",
            dragging && "border-primary bg-primary/5 text-foreground",
          )}
        >
          <FilePlus2 className="size-4" aria-hidden="true" />
          {files.length > 0 ? "Escolher mais" : kinds === "pdf" ? "Escolha ou solte PDFs aqui" : "Escolha ou solte PDFs e notas aqui"}
        </button>
        {!required && files.length === 0 ? (
          <p className="text-xs text-muted-foreground">Este fluxo também roda sem nenhum arquivo.</p>
        ) : null}
        <DialogFooter>
          <Button variant="outline" onClick={onClose}>
            Cancelar
          </Button>
          <Button
            disabled={required && files.length === 0}
            data-testid="flow-run-start"
            onClick={() => {
              onStart(files);
              onClose();
            }}
          >
            <Play data-icon="inline-start" />
            {mode === "test" ? "Testar" : "Rodar"}
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
}
