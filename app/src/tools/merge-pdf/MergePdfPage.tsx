import { useEffect, useState } from "react";
import { AnimateIcon } from "@animate-ui/react/icons";
import { Lock, MessageCircle } from "lucide-react";

import { claimFileDrops } from "@/api";
import { useIncomingFiles, useNavigation } from "@/app/navigation";
import { useUnsavedWork } from "@/app/unsaved";
import { FileText } from "@/components/animate-ui/icons/file-text";
import { FolderOpen } from "@/components/animate-ui/icons/folder-open";
import { Layers } from "@/components/animate-ui/icons/layers";
import { SuccessCard, type SuccessCardAction, type SuccessCardFact } from "@/components/SuccessCard";
import { useChat } from "@/folio/chat";
import { useFolio } from "@/folio/folio";
import { usePanel } from "@/panel/panel";
import { isNotePath } from "@/tools/markdown-reader/links";
import { findTool } from "@/tools/registry";
import { copy, formatBytes } from "./copy";
import { splitPath } from "./list";
import { MergeDropZone } from "./MergeDropZone";
import { MergeList } from "./MergeList";
import { MERGE_TOOL_ID, useMerger } from "./merger";

/** Mesclar PDFs: drop/pick files, arrange their order, and merge into one PDF. */
export function MergePdfPage() {
  const {
    rows,
    isMerging,
    lastResult,
    shouldFocusResult,
    addPaths,
    resetForNewMerge,
    revealOutput,
  } = useMerger();
  const { playSound } = useFolio();
  const { askFolioWithFile } = useChat();
  const { openDocument } = usePanel();
  const { openTool } = useNavigation();
  const [isDragging, setIsDragging] = useState(false);
  const [focusEmptySeq, setFocusEmptySeq] = useState(0);

  useUnsavedWork((rows.length > 0 && !lastResult) || isMerging);

  useIncomingFiles(MERGE_TOOL_ID, (files) => {
    void addPaths(files);
  });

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

  const protectReady = findTool("protect-pdf")?.status === "ready";

  const renderResult = () => {
    if (!lastResult) return null;
    const { fileName, folder } = splitPath(lastResult.output);
    const facts: SuccessCardFact[] = [
      { value: copy.fileCount(lastResult.files) },
      { value: copy.pageCount(lastResult.pages) },
      { value: formatBytes(lastResult.bytes) },
    ];
    if (folder) {
      facts.push({ label: "Pasta", value: folder, title: lastResult.output });
    }

    const secondaryActions: SuccessCardAction[] = [
      {
        label: copy.revealFile,
        icon: FolderOpen,
        onClick: () => {
          playSound("click");
          void revealOutput(lastResult.output);
        },
      },
      {
        label: "Perguntar ao Folio",
        icon: MessageCircle,
        onClick: () => {
          askFolioWithFile(lastResult.output);
        },
      },
    ];
    if (protectReady) {
      secondaryActions.push({
        label: copy.protectPdf,
        icon: Lock,
        onClick: () => {
          playSound("click");
          openTool("protect-pdf", [lastResult.output]);
        },
      });
    }
    secondaryActions.push({
      label: copy.mergeOthers,
      icon: Layers,
      onClick: () => {
        playSound("click");
        resetForNewMerge();
        setFocusEmptySeq((n) => n + 1);
      },
    });

    return (
      <SuccessCard
        tone="success"
        title={copy.mergeSuccessTitle(lastResult.files)}
        description={fileName || lastResult.output}
        facts={facts}
        primaryAction={{
          label: copy.viewPdf,
          icon: FileText,
          onClick: () => {
            playSound("click");
            openDocument({ kind: "pdf", path: lastResult.output });
          },
        }}
        secondaryActions={secondaryActions}
        autoFocus={shouldFocusResult}
      />
    );
  };

  return (
    <div className="mx-auto flex w-full max-w-3xl flex-col gap-5 px-6 pt-12 pb-28 sm:gap-6 sm:px-10 sm:pt-14 sm:pb-32">
      <header className="flex flex-col gap-3">
        <AnimateIcon animateOnHover asChild>
          <span className="grid size-14 place-items-center rounded-2xl bg-primary/10 text-primary">
            <Layers className="size-7" />
          </span>
        </AnimateIcon>
        <h1 className="font-heading text-4xl font-semibold tracking-tight">{copy.title}</h1>
        <p className="text-muted-foreground">{copy.description}</p>
      </header>

      {lastResult ? (
        renderResult()
      ) : rows.length === 0 ? (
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
