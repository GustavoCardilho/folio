import { useState, type ReactNode } from "react";

import { ChevronDown } from "@/components/animate-ui/icons/chevron-down";
import { Badge } from "@/components/ui/badge";
import { cn } from "@/lib/utils";
import { copy, propertyLabel } from "./copy";
import type { LinkTarget } from "./links";
import { fold } from "./text";
import type { NoteProperty } from "./types";

/** Shown first, in this order. The rest waits behind "Mais detalhes". */
const MAIN = ["title", "authors", "year", "doi", "keywords", "source", "converted_at"];
const CHIPS = new Set(["keywords", "tags"]);

/** For comparing titles: spacing and punctuation differ between the PDF's metadata and its page. */
const plain = (text: string) => fold(text).replace(/[^\p{L}\p{N}]+/gu, "");

/** The note's frontmatter as a compact block, like Notion's page properties. */
export function Properties({
  properties,
  title,
  onFollow,
}: {
  properties: NoteProperty[];
  /** The title above the block, which is not repeated; `null` while it is not known. */
  title: string | null;
  onFollow: (target: LinkTarget) => void;
}) {
  const [open, setOpen] = useState(false);
  const repeated = (value: string | string[]) => title === null || (typeof value === "string" && plain(value) === plain(title));
  const filled = properties.filter(({ key, value }) => value.length > 0 && !(key === "title" && repeated(value)));
  const main = MAIN.flatMap((key) => filled.find((property) => property.key === key) ?? []);
  const others = filled.filter(({ key }) => !MAIN.includes(key));
  // A hand-written note may have only unknown keys: no reason to hide them.
  const collapsible = main.length > 0 && others.length > 0;
  const shown = collapsible && !open ? main : [...main, ...others];
  if (shown.length === 0) return null;

  return (
    <div className="mt-6 border-y py-3 text-sm">
      <dl className="flex flex-col gap-1">
        {shown.map((property, index) => (
          <div key={`${property.key}-${index}`} className="flex gap-4 py-0.5">
            <dt className="w-32 shrink-0 truncate text-muted-foreground" title={property.key}>
              {propertyLabel(property.key)}
            </dt>
            <dd className="min-w-0 flex-1 break-words select-text">{renderValue(property, onFollow)}</dd>
          </div>
        ))}
      </dl>
      {collapsible ? (
        <button
          type="button"
          aria-expanded={open}
          onClick={() => setOpen((prev) => !prev)}
          className="mt-1.5 -ml-1 flex items-center gap-1 rounded-sm px-1 py-0.5 text-xs text-muted-foreground outline-none hover:text-foreground focus-visible:ring-2 focus-visible:ring-ring/50"
        >
          <ChevronDown size={14} className={cn("transition-transform", open && "rotate-180")} />
          {open ? copy.fewerProperties : copy.moreProperties}
        </button>
      ) : null}
    </div>
  );
}

function renderValue({ key, value }: NoteProperty, onFollow: (target: LinkTarget) => void): ReactNode {
  if (Array.isArray(value)) {
    if (!CHIPS.has(key)) return value.join(", ");
    return (
      <span className="flex flex-wrap gap-1.5">
        {value.map((item, index) => (
          <Badge key={index} variant="secondary" className="h-auto max-w-full font-normal whitespace-normal">
            {item}
          </Badge>
        ))}
      </span>
    );
  }
  if (key === "doi" && /^10\.\d+\/\S+$/.test(value)) {
    const url = `https://doi.org/${encodeURI(value)}`;
    return (
      <button
        type="button"
        role="link"
        title={url}
        onClick={() => onFollow({ kind: "external", url })}
        className="rounded-sm text-left break-all underline decoration-primary/55 decoration-[1.5px] underline-offset-3 outline-none hover:decoration-primary focus-visible:ring-2 focus-visible:ring-ring/50"
      >
        {value}
      </button>
    );
  }
  if (key === "converted_at") {
    const date = new Date(value);
    if (!Number.isNaN(date.getTime())) return date.toLocaleString("pt-BR", { dateStyle: "long", timeStyle: "short" });
  }
  return <span className="whitespace-pre-line">{value}</span>;
}
