import { useEffect, useRef, useState, type RefObject } from "react";

import { cn } from "@/lib/utils";
import { copy } from "./copy";

interface Heading {
  id: string;
  text: string;
  level: number;
}

/** A heading counts as reached once it is this close to the top of the window. */
const REACHED = 96;

/**
 * The note's headings, beside the text on wide windows. Read from the page
 * after it renders, so it always matches what is there.
 */
export function Outline({
  article,
  scroller,
  onSelect,
}: {
  article: RefObject<HTMLElement | null>;
  scroller: RefObject<HTMLElement | null>;
  onSelect: (id: string) => void;
}) {
  const [headings, setHeadings] = useState<Heading[]>([]);
  const [active, setActive] = useState(-1);

  useEffect(() => {
    const root = scroller.current;
    const elements = [...(article.current?.querySelectorAll<HTMLElement>(":is(h1, h2, h3, h4)[id^='s-']") ?? [])];
    if (!root || elements.length === 0) return;
    const top = Math.min(...elements.map((el) => Number(el.tagName[1])));
    setHeadings(
      elements.map((el) => ({ id: el.id, text: el.textContent ?? "", level: Number(el.tagName[1]) - top })),
    );

    let frame = 0;
    const update = () => {
      frame = 0;
      // Headings are in page order: search instead of measuring all of them.
      let low = 0;
      let high = elements.length;
      while (low < high) {
        const middle = (low + high) >> 1;
        if (elements[middle].getBoundingClientRect().top <= REACHED) low = middle + 1;
        else high = middle;
      }
      const atEnd = root.scrollTop > 0 && root.scrollTop + root.clientHeight >= root.scrollHeight - 2;
      setActive(atEnd ? elements.length - 1 : low - 1);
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
  }, [article, scroller]);

  // Keep the active item in view in an outline taller than the window.
  const nav = useRef<HTMLElement>(null);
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
              style={{ paddingLeft: `${0.75 + Math.min(heading.level, 3) * 0.75}rem` }}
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
