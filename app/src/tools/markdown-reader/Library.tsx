import {
  useCallback,
  useDeferredValue,
  useEffect,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
  type KeyboardEvent,
  type ReactNode,
  type RefObject,
} from "react";
import { AnimateIcon } from "@animate-ui/react/icons";

import { useConfig } from "@/app/config";
import { toolView, useNavigation } from "@/app/navigation";
import { BookOpen } from "@/components/animate-ui/icons/book-open";
import { FileText } from "@/components/animate-ui/icons/file-text";
import { FolderOpen } from "@/components/animate-ui/icons/folder-open";
import { Search } from "@/components/animate-ui/icons/search";
import { X } from "@/components/animate-ui/icons/x";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Skeleton } from "@/components/ui/skeleton";
import { copy } from "./copy";
import { filterNotes, formatAuthors, formatDate, indexNotes, moveActive, visibleRange } from "./note-list";
import type { NoteSummary } from "./types";

const ROW_HEIGHT = 60;

/** What stays while a note is open, so going back lands in the same place. */
export interface LibraryState {
  query: string;
  scrollTop: number;
  lastOpened: string | null;
}

/** The notes in the destination folder. */
export function Library({
  notes,
  error,
  state,
  onOpen,
  onOpenFile,
  onRetry,
}: {
  /** `null` while the first list is on its way. */
  notes: NoteSummary[] | null;
  error: string | null;
  state: RefObject<LibraryState>;
  onOpen: (path: string) => void;
  onOpenFile: () => void;
  onRetry: () => void;
}) {
  const { config, loading } = useConfig();
  const { navigate } = useNavigation();
  const scroller = useRef<HTMLDivElement>(null);
  const filter = useRef<HTMLInputElement>(null);
  const list = useRef<HTMLUListElement>(null);
  const [query, setQuery] = useState(state.current.query);
  const deferredQuery = useDeferredValue(query);

  const index = useMemo(() => indexNotes(notes ?? []), [notes]);
  const shown = useMemo(() => filterNotes(index, deferredQuery), [index, deferredQuery]);
  const ready = notes !== null && notes.length > 0;

  function changeQuery(next: string) {
    state.current.query = next;
    setQuery(next);
    // Results start at the top, but the header stays where it was.
    const top = list.current?.offsetTop ?? 0;
    if (scroller.current && scroller.current.scrollTop > top) scroller.current.scrollTop = top - 64;
  }

  useLayoutEffect(() => {
    if (ready && scroller.current) scroller.current.scrollTop = state.current.scrollTop;
  }, [ready, state]);

  return (
    <div
      ref={scroller}
      onScroll={(event) => {
        state.current.scrollTop = event.currentTarget.scrollTop;
      }}
      className="h-svh overflow-y-auto"
    >
      <div className="mx-auto flex w-full max-w-3xl flex-col px-10 pt-16 pb-28">
        <header className="flex flex-col gap-3">
          <AnimateIcon animateOnHover asChild>
            <span className="grid size-14 place-items-center rounded-2xl bg-primary/10 text-primary">
              <BookOpen className="size-7" />
            </span>
          </AnimateIcon>
          <div className="flex flex-wrap items-end justify-between gap-x-6 gap-y-3">
            <h1 className="font-heading text-4xl font-semibold tracking-tight">{copy.title}</h1>
            <AnimateIcon animateOnHover asChild>
              <Button variant={ready ? "outline" : "default"} size="lg" onClick={onOpenFile}>
                <FolderOpen />
                {copy.openFile}
              </Button>
            </AnimateIcon>
          </div>
          <p className="text-muted-foreground">{copy.description}</p>
        </header>

        {ready ? (
          <>
            <div className="sticky top-0 z-10 mt-6 flex items-center gap-3 bg-background py-3">
              <div className="relative flex-1">
                <Search
                  size={16}
                  className="pointer-events-none absolute top-1/2 left-3 -translate-y-1/2 text-muted-foreground"
                />
                <Input
                  ref={filter}
                  value={query}
                  onChange={(event) => changeQuery(event.target.value)}
                  onKeyDown={(event) => {
                    if (event.key === "Escape" && query) changeQuery("");
                    if (event.key === "ArrowDown") {
                      event.preventDefault();
                      list.current?.querySelector<HTMLElement>("button[tabindex='0']")?.focus();
                    }
                  }}
                  aria-label={copy.filterLabel}
                  placeholder={copy.filterPlaceholder}
                  spellCheck={false}
                  className="h-9 pr-9 pl-9"
                />
                {query ? (
                  <Button
                    variant="ghost"
                    size="icon-xs"
                    aria-label={copy.clearFilter}
                    className="absolute top-1.5 right-1.5 text-muted-foreground"
                    onClick={() => {
                      changeQuery("");
                      filter.current?.focus();
                    }}
                  >
                    <X />
                  </Button>
                ) : null}
              </div>
              <span role="status" className="shrink-0 text-xs text-muted-foreground tabular-nums">
                {copy.count(shown.length, notes.length)}
              </span>
            </div>
            {shown.length > 0 ? (
              <NoteList key={deferredQuery} notes={shown} list={list} scroller={scroller} state={state} onOpen={onOpen} />
            ) : (
              <p className="py-16 text-center text-muted-foreground">{copy.noMatch}</p>
            )}
          </>
        ) : loading || (notes === null && !error) ? (
          <ListSkeleton />
        ) : error ? (
          <Empty title={copy.listError} text={error}>
            <Button variant="outline" onClick={onRetry}>
              {copy.retry}
            </Button>
          </Empty>
        ) : config.vault ? (
          <Empty title={copy.emptyTitle} text={copy.emptyText}>
            <AnimateIcon animateOnHover asChild>
              <Button variant="outline" onClick={() => navigate(toolView("pdf-to-markdown"))}>
                <FileText />
                {copy.convert}
              </Button>
            </AnimateIcon>
          </Empty>
        ) : (
          <Empty title={copy.noDestinationTitle} text={copy.noDestinationText}>
            <AnimateIcon animateOnHover asChild>
              <Button variant="outline" onClick={() => navigate("integrations")}>
                <FolderOpen />
                {copy.chooseDestination}
              </Button>
            </AnimateIcon>
          </Empty>
        )}
      </div>
    </div>
  );
}

/**
 * Draws only the rows in view. One row takes part in the tab order; the
 * arrows, Page Up/Down, Home and End move between rows.
 */
function NoteList({
  notes,
  list,
  scroller,
  state,
  onOpen,
}: {
  notes: NoteSummary[];
  list: RefObject<HTMLUListElement | null>;
  scroller: RefObject<HTMLDivElement | null>;
  state: RefObject<LibraryState>;
  onOpen: (path: string) => void;
}) {
  const now = useMemo(() => Date.now(), [notes]);
  const [range, setRange] = useState({ start: 0, end: Math.min(notes.length, 20) });
  const [active, setActive] = useState(() =>
    Math.max(0, notes.findIndex((note) => note.path === state.current.lastOpened)),
  );
  const focusActive = useRef(state.current.lastOpened !== null);

  const measure = useCallback(() => {
    if (!scroller.current || !list.current) return;
    const { scrollTop, clientHeight } = scroller.current;
    const next = visibleRange(scrollTop - list.current.offsetTop, clientHeight, ROW_HEIGHT, notes.length);
    setRange((prev) => (prev.start === next.start && prev.end === next.end ? prev : next));
  }, [list, notes.length, scroller]);

  useLayoutEffect(measure, [measure]);
  useEffect(() => {
    const root = scroller.current;
    if (!root) return;
    const observer = new ResizeObserver(measure);
    observer.observe(root);
    root.addEventListener("scroll", measure, { passive: true });
    return () => {
      observer.disconnect();
      root.removeEventListener("scroll", measure);
    };
  }, [measure, scroller]);

  // Focus follows the active row once it is drawn.
  useEffect(() => {
    if (!focusActive.current) return;
    const row = list.current?.querySelector<HTMLElement>(`[data-index="${active}"]`);
    if (!row) return;
    focusActive.current = false;
    state.current.lastOpened = null;
    row.focus({ preventScroll: true });
  }, [active, list, range, state]);

  function onKeyDown(event: KeyboardEvent) {
    const page = Math.max(1, Math.floor((scroller.current?.clientHeight ?? 0) / ROW_HEIGHT) - 2);
    const next = moveActive(event.key, active, notes.length, page);
    if (next === null || event.ctrlKey || event.metaKey || event.altKey || !scroller.current || !list.current) return;
    event.preventDefault();
    focusActive.current = true;
    setActive(next);
    // Keep the row clear of the sticky filter above.
    const top = list.current.offsetTop + next * ROW_HEIGHT;
    const { scrollTop, clientHeight } = scroller.current;
    if (top < scrollTop + 64) scroller.current.scrollTop = top - 64;
    else if (top + ROW_HEIGHT > scrollTop + clientHeight) scroller.current.scrollTop = top + ROW_HEIGHT - clientHeight;
  }

  // The tab stop must be a row that exists.
  const tabStop = active >= range.start && active < range.end ? active : range.start;

  return (
    <ul
      ref={list}
      aria-label={copy.listLabel}
      onKeyDown={onKeyDown}
      className="relative -mx-3"
      style={{ height: notes.length * ROW_HEIGHT }}
    >
      {notes.slice(range.start, range.end).map((note, offset) => {
        const index = range.start + offset;
        const details = [formatAuthors(note.authors), note.year, note.folder].filter(Boolean).join(" · ");
        return (
          <li
            key={note.path}
            aria-setsize={notes.length}
            aria-posinset={index + 1}
            className="absolute inset-x-0"
            style={{ top: index * ROW_HEIGHT, height: ROW_HEIGHT }}
          >
            <button
              type="button"
              data-index={index}
              tabIndex={index === tabStop ? 0 : -1}
              onFocus={() => setActive(index)}
              onClick={() => onOpen(note.path)}
              title={note.fileName}
              className="flex size-full items-center gap-4 rounded-lg px-3 text-left transition-colors outline-none hover:bg-muted/60 focus-visible:bg-muted/60 focus-visible:ring-2 focus-visible:ring-ring/50 focus-visible:ring-inset"
            >
              <span className="flex min-w-0 flex-1 flex-col">
                <span className="truncate text-[15px] font-medium">{note.title}</span>
                <span className="truncate text-[13px] text-muted-foreground">{details || note.fileName}</span>
              </span>
              <span className="shrink-0 text-xs text-muted-foreground tabular-nums">
                {formatDate(note.modifiedMs, now)}
              </span>
            </button>
          </li>
        );
      })}
    </ul>
  );
}

function ListSkeleton() {
  return (
    <div role="status" className="mt-10 flex animate-in flex-col gap-6 fill-mode-both delay-200 fade-in">
      <span className="sr-only">{copy.loading}</span>
      {[0, 1, 2, 3, 4].map((row) => (
        <div key={row} className="flex flex-col gap-2">
          <Skeleton className="h-4 w-3/5" />
          <Skeleton className="h-3 w-2/5" />
        </div>
      ))}
    </div>
  );
}

function Empty({ title, text, children }: { title: string; text: string; children: ReactNode }) {
  return (
    <section className="mt-10 flex flex-col items-center rounded-2xl border border-dashed bg-card/40 px-8 py-14 text-center">
      <h2 className="font-heading text-2xl font-medium tracking-tight">{title}</h2>
      <p className="mt-2 max-w-md text-pretty text-muted-foreground">{text}</p>
      <div className="mt-6">{children}</div>
    </section>
  );
}
