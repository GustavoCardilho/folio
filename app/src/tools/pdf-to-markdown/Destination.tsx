import { useEffect, useState } from "react";
import { AnimateIcon } from "@animate-ui/react/icons";
import { motion } from "motion/react";
import { spring, useTempoTransition } from "@animate-ui/react/utils/motion";

import { defaultDestination } from "@/api";
import { FolderOpen } from "@/components/animate-ui/icons/folder-open";
import { SavedBadge, useSavedConfirmation } from "@/components/SavedBadge";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import { useConfig } from "@/app/config";
import { DEFAULT_FOLDER } from "@/state";
import { copy } from "./copy";
import { useConverter } from "./converter";

function previewDestination(vault: string, folder: string): string {
  const sep = vault.includes("\\") && !vault.includes("/") ? "\\" : "/";
  const sub = folder.trim() || DEFAULT_FOLDER;
  return `${vault.replace(/[\\/]+$/, "")}${sep}${sub}`;
}

/** Notion-like property row: `Destino  <vault>/<subfolder>  [Alterar]`. */
export function DestinationRow() {
  const { config } = useConfig();
  const { saveFolder, pickDestination } = useConverter();
  const [draft, setDraft] = useState(config.folder);
  const { saved, markSaved } = useSavedConfirmation();

  // Follow saves made elsewhere (the empty state, "Alterar").
  useEffect(() => setDraft(config.folder), [config.folder]);

  const commit = async () => {
    const next = draft.trim() || DEFAULT_FOLDER;
    setDraft(next);
    if (await saveFolder(next)) markSaved();
  };

  const handlePick = async () => {
    if (await pickDestination()) markSaved();
  };

  return (
    <div className="group/destination flex min-h-9 items-center gap-3 rounded-md text-sm">
      <span className="flex w-24 shrink-0 items-center gap-2 text-muted-foreground sm:w-28">
        <FolderOpen className="size-4" />
        {copy.destinationLabel}
      </span>
      <div className="flex min-w-0 flex-1 items-center rounded-md px-1.5 py-1 transition-colors hover:bg-accent/70">
        <span className="truncate text-muted-foreground" title={config.vault ?? ""}>
          {config.vault}
        </span>
        <span className="px-0.5 text-muted-foreground/60">/</span>
        <input
          aria-label="Subpasta"
          title={copy.destinationHint}
          value={draft}
          placeholder={DEFAULT_FOLDER}
          onChange={(event) => setDraft(event.target.value)}
          onBlur={() => void commit()}
          onKeyDown={(event) => {
            if (event.key === "Enter") event.currentTarget.blur();
            if (event.key === "Escape") {
              setDraft(config.folder);
              // Blur after the revert lands, so commit() sees the old value.
              const input = event.currentTarget;
              requestAnimationFrame(() => input.blur());
            }
          }}
          style={{ width: `${Math.max(draft.length, 4) + 1}ch` }}
          className="min-w-0 rounded-sm bg-transparent px-0.5 font-medium text-foreground outline-none focus-visible:ring-2 focus-visible:ring-ring/50"
        />
      </div>
      <SavedBadge visible={saved} />
      <AnimateIcon animateOnHover asChild>
        <Button variant="ghost" size="sm" onClick={() => void handlePick()}>
          <FolderOpen />
          {copy.changeDestination}
        </Button>
      </AnimateIcon>
    </div>
  );
}

/** Shown instead of the drop zone until there is somewhere to put the notes. */
export function EmptyDestination() {
  const { pickDestination, setDestinationPath } = useConverter();
  const { config } = useConfig();
  const [folder, setFolder] = useState(config.folder);
  const [defaultPath, setDefaultPath] = useState<string | null>(null);
  const pop = useTempoTransition(spring.entrance);

  useEffect(() => {
    let active = true;
    defaultDestination()
      .then((dir) => {
        if (active) setDefaultPath(dir);
      })
      .catch(() => {
        // Outside Tauri or Documents dir unavailable: fall back to manual folder picker.
      });
    return () => {
      active = false;
    };
  }, []);

  return (
    <motion.section
      initial={{ opacity: 0, y: 12, scale: 0.98 }}
      animate={{ opacity: 1, y: 0, scale: 1 }}
      transition={pop}
      className="flex flex-col items-center rounded-2xl border border-dashed bg-card/40 px-6 py-12 text-center sm:px-8 sm:py-14"
    >
      <AnimateIcon animate loop asChild>
        <span className="mb-5 grid size-16 place-items-center rounded-2xl bg-primary/10 text-primary">
          <FolderOpen className="size-8" />
        </span>
      </AnimateIcon>
      <h2 className="font-heading text-2xl font-medium tracking-tight">{copy.emptyTitle}</h2>
      <p className="mt-2 max-w-md text-muted-foreground">{copy.emptyText}</p>

      <div className="mt-8 flex w-full max-w-xs flex-col gap-1.5 text-left">
        <Label htmlFor="empty-subfolder">{copy.emptySubfolderLabel}</Label>
        <Input
          id="empty-subfolder"
          value={folder}
          placeholder={DEFAULT_FOLDER}
          onChange={(event) => setFolder(event.target.value)}
        />
        <p className="text-xs text-muted-foreground">{copy.emptySubfolderHint}</p>
      </div>

      {defaultPath ? (
        <>
          <div className="mt-6 flex flex-wrap items-center justify-center gap-2.5">
            <AnimateIcon animateOnHover asChild>
              <Button
                size="lg"
                className="px-4"
                onClick={() => void setDestinationPath(defaultPath, folder)}
              >
                <FolderOpen />
                {copy.useDefaultDestination}
              </Button>
            </AnimateIcon>
            <Button
              variant="outline"
              size="lg"
              className="px-4"
              onClick={() => void pickDestination(folder)}
            >
              {copy.chooseOtherFolder}
            </Button>
          </div>
          <p className="mt-3 max-w-full truncate font-mono text-xs text-muted-foreground/90">
            {previewDestination(defaultPath, folder)}
          </p>
        </>
      ) : (
        <AnimateIcon animateOnHover asChild>
          <Button size="lg" className="mt-6 px-4" onClick={() => void pickDestination(folder)}>
            <FolderOpen />
            {copy.emptyButton}
          </Button>
        </AnimateIcon>
      )}
      <p className="mt-2 text-xs text-muted-foreground/80">{copy.configHint}</p>
    </motion.section>
  );
}
