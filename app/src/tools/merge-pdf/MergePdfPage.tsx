import { useEffect, useState } from "react";
import { AnimateIcon } from "@animate-ui/react/icons";

import { claimFileDrops } from "@/api";
import { Layers } from "@/components/animate-ui/icons/layers";
import { useFolio } from "@/folio/folio";
import { isNotePath } from "@/tools/markdown-reader/links";
import { copy } from "./copy";
import { MergeDropZone } from "./MergeDropZone";
import { MergeList } from "./MergeList";
import { useMerger } from "./merger";

/** Mesclar PDFs: drop/pick files, arrange their order, and merge into one PDF. */
export function MergePdfPage() {
  const { rows, isMerging, addPaths } = useMerger();
  const { playSound } = useFolio();
  const [isDragging, setIsDragging] = useState(false);
  const [focusEmptySeq, setFocusEmptySeq] = useState(0);

  // Claim every non-note drop while on this page; `.md` notes still go to the reader offer.
  useEffect(
    () =>
      claimFileDrops({
        accepts: (path) => !isNotePath(path),
        onDragStateChange: (dragging) => setIsDragging(dragging),
        onDrop: (paths) => {
          playSound("drop");
          void addPaths(paths);
        },
      }),
    [addPaths, playSound],
  );

  // Clear drag highlight when a merge starts.
  useEffect(() => {
    if (isMerging) setIsDragging(false);
  }, [isMerging]);

  return (
    <div className="mx-auto flex w-full max-w-3xl flex-col gap-5 px-6 pt-12 pb-20 sm:gap-6 sm:px-10 sm:pt-14 sm:pb-24">
      <header className="flex flex-col gap-3">
        <AnimateIcon animateOnHover asChild>
          <span className="grid size-14 place-items-center rounded-2xl bg-primary/10 text-primary">
            <Layers className="size-7" />
          </span>
        </AnimateIcon>
        <h1 className="font-heading text-4xl font-semibold tracking-tight">{copy.title}</h1>
        <p className="text-muted-foreground">{copy.description}</p>
      </header>

      {rows.length === 0 ? (
        <MergeDropZone isDragging={isDragging} focusChooseFilesSeq={focusEmptySeq} />
      ) : (
        <>
          <MergeDropZone isDragging={isDragging} compact />
          <MergeList onListEmptied={() => setFocusEmptySeq((n) => n + 1)} />
        </>
      )}
    </div>
  );
}
