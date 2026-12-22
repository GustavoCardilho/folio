import { useEffect, useRef, useState, type RefObject } from "react";

import { cn } from "@/lib/utils";
import { copy } from "./copy";
import type { NoteHeading } from "./parse";

/** A heading counts as reached once it is this close to the top of the window. */
const REACHED = 96;

/** The note's headings, beside the text on wide windows. */
export function Outline({
  headings,
  article,
  scroller,
  onSelect,
}: {
  headings: NoteHeading[];
  article: RefObject<HTMLElement | null>;
  scroller: RefObject<HTMLElement | null>;
  onSelect: (id: string) => void;
}) {
  const [active, setActive] = useState(-1);
  const nav = useRef<HTMLElement>(null);

  useEffect(() => {
    const root = scroller.current;
    if (!root || headings.length === 0) return;
    // Filled as they are needed: a long note is still being added to the page.
    const elements = new Map<string, HTMLElement>();
    const topOf = ({ id }: NoteHeading): number => {
      let element = elements.get(id);
      if (!element?.isConnected) {
        element = article.current?.querySelector<HTMLElement>(`#${CSS.escape(id)}`) ?? undefined;
        if (!element) return Number.POSITIVE_INFINITY;
        elements.set(id, element);
      }
      return element.getBoundingClientRect().top - root.getBoundingClientRect().top;
    };

    let frame = 0;
    const update = () => {
      frame = 0;
      // Headings are in page order: search instead of measuring all of them.
      let low = 0;
      let high = headings.length;
      while (low < high) {
        const middle = (low + high) >> 1;
        if (topOf(headings[middle]) <= REACHED) low = middle + 1;
        else high = middle;
      }
      const atEnd = root.scrollTop > 0 && root.scrollTop + root.clientHeight >= root.scrollHeight - 2;
      const last = headings.length - 1;
      setActive(atEnd && Number.isFinite(topOf(headings[last])) ? last : low - 1);
    };
    const onScroll = () => {
      frame ||= requestAnimationFrame(update);
    };
    update();
    root.addEventListener("scroll", onScroll, { passive: true });
    return () => {
      root.removeEventListener("scroll", onScroll);
      cancelAnimationFrame(frame);
    };
  }, [article, headings, scroller]);

  // Keep the active item in view in an outline taller than the window.
  useEffect(() => {
    const item = nav.current?.querySelector<HTMLElement>("[aria-current]");
    if (!nav.current || !item) return;
    const list = nav.current.getBoundingClientRect();
    const box = item.getBoundingClientRect();
    if (box.top < list.top || box.bottom > list.bottom) {
      nav.current.scrollTop += box.top - list.top - list.height / 2;
    }
  }, [active]);

  if (headings.length < 2) return null;
  const top = Math.min(...headings.map(({ level }) => level));
  return (
    <nav ref={nav} aria-label={copy.outline} className="max-h-[calc(100svh-8rem)] overflow-y-auto pb-4 text-[13px]">
      <p className="mb-2 pl-3 text-xs font-medium text-muted-foreground">{copy.outline}</p>
      <ul className="border-l">
        {headings.map((heading, index) => (
          <li key={heading.id}>
            <button
              type="button"
              aria-current={index === active ? "location" : undefined}
              onClick={() => onSelect(heading.id)}
              style={{ paddingLeft: `${0.75 + (heading.level - top) * 0.75}rem` }}
              className={cn(
                "-ml-px block w-full border-l py-1 pr-2 text-left leading-snug text-pretty transition-colors outline-none hover:text-foreground focus-visible:ring-2 focus-visible:ring-ring/50 focus-visible:ring-inset",
                index === active ? "border-primary font-medium text-foreground" : "border-transparent text-muted-foreground",
              )}
            >
              {heading.text}
            </button>
          </li>
        ))}
      </ul>
    </nav>
  );
}
