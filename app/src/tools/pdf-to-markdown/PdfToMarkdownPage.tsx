import { AnimateIcon } from "@animate-ui/react/icons";

import { useConfig } from "@/app/config";
import { useIncomingFiles } from "@/app/navigation";
import { FileText } from "@/components/animate-ui/icons/file-text";
import { useConverter } from "./converter";
import { ConvertOptions } from "./ConvertOptions";
import { copy } from "./copy";
import { DestinationRow, EmptyDestination } from "./Destination";
import { DropZone } from "./DropZone";
import { Queue } from "./Queue";

/** PDF → Markdown: a destination, a drop zone, three options and the live queue. */
export function PdfToMarkdownPage() {
  const { config, loading } = useConfig();
  const { submitPaths } = useConverter();

  useIncomingFiles("pdf-to-markdown", (files) => {
    if (config.vault) void submitPaths(files);
  });

  return (
    <div className="mx-auto flex w-full max-w-3xl flex-col gap-7 px-6 pt-14 pb-24 sm:gap-8 sm:px-10 sm:pt-16 sm:pb-28">
      <header className="flex flex-col gap-3">
        <AnimateIcon animateOnHover asChild>
          <span className="grid size-14 place-items-center rounded-2xl bg-primary/10 text-primary">
            <FileText className="size-7" />
          </span>
        </AnimateIcon>
        <h1 className="font-heading text-4xl font-semibold tracking-tight">{copy.title}</h1>
        <p className="text-muted-foreground">{copy.description}</p>
      </header>

      {loading ? null : config.vault ? (
        <>
          <DestinationRow />
          <DropZone />
          <ConvertOptions />
          <Queue />
        </>
      ) : (
        <EmptyDestination />
      )}
    </div>
  );
}
