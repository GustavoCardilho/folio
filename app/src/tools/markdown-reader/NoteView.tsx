import { useCallback, useEffect, useMemo, useRef, useState, type ReactNode, type RefObject } from "react";
import { FileQuestion } from "lucide-react";
import { AnimateIcon } from "@animate-ui/react/icons";

import { openExternal, openInObsidian, readNote, resolveNoteLink } from "@/api";
import { ArrowLeft } from "@/components/animate-ui/icons/arrow-left";
import { Check } from "@/components/animate-ui/icons/check";
import { Copy } from "@/components/animate-ui/icons/copy";
import { ExternalLink } from "@/components/animate-ui/icons/external-link";
import { FolderOpen } from "@/components/animate-ui/icons/folder-open";
import { Button } from "@/components/ui/button";
import { Skeleton } from "@/components/ui/skeleton";
import { useFolio } from "@/folio/folio";
import { usePreferences } from "@/settings/preferences";
import type { AnimatedIcon } from "@/tools/types";
import { copy, noteErrorCopy } from "./copy";
import type { LinkTarget } from "./links";
import { NoteBoundary, NoteMarkdown, PlainText } from "./NoteBody";
import { NoteContext } from "./note-context";
import { Outline } from "./Outline";
import { Properties } from "./Properties";
import { useReader } from "./reader";
import { headingId, splitTitle } from "./text";
import type { NoteDocument } from "./types";

/** Above this many characters, rendering takes seconds: ask first. */
const LARGE_NOTE = 1_000_000;

type Loaded = { path: string; note: NoteDocument } | { path: string; error: unknown };

/** Reads a note. An answer for a path that is no longer the open one is never returned. */
function useNote(path: string): { loaded: Loaded | null; retry: () => void } {
  const [loaded, setLoaded] = useState<Loaded | null>(null);
  const [attempt, setAttempt] = useState(0);

  useEffect(() => {
    let live = true;
    readNote(path)
      .then((note) => live && setLoaded({ path, note }))
      .catch((error: unknown) => live && setLoaded({ path, error }));
    return () => {
      live = false;
    };
  }, [path, attempt]);

  const retry = useCallback(() => {
    setLoaded(null);
    setAttempt((n) => n + 1);
  }, []);
  return { loaded: loaded?.path === path ? loaded : null, retry };
}

/** One open note: a slim toolbar over the page. */
export function NoteView({ path, onOpenFile }: { path: string; onOpenFile: () => void }) {
  const { closeNote, goBack } = useReader();
  const { loaded, retry } = useNote(path);
  const { say } = useFolio();
  const { preferences } = usePreferences();
  const scroller = useRef<HTMLDivElement>(null);
  /** The part of the next note a `[[note#heading]]` link asked for. */
  const pendingHeading = useRef<{ path: string; heading: string } | null>(null);
  const note = loaded && "note" in loaded ? loaded.note : null;

  async function openObsidian() {
    try {
      await openInObsidian(path);
    } catch (err) {
      say({ tone: "error", text: copy.obsidianError, detail: String(err) });
    }
  }

  return (
    <div
      ref={scroller}
      data-note-scroll=""
      tabIndex={-1}
      className="@container h-svh overflow-y-auto outline-none"
    >
      <div className="sticky top-0 z-10 flex h-13 items-center gap-1 border-b border-border/60 bg-background pr-3 pl-12">
        <ToolbarButton icon={ArrowLeft} label={copy.backToNotes} onClick={closeNote} labelled />
        {goBack ? (
          <Button variant="ghost" size="sm" className="shrink-0 text-muted-foreground" title={copy.backHint} onClick={goBack}>
            {copy.back}
          </Button>
        ) : null}
        <span className="min-w-0 flex-1 truncate px-2 text-[13px] text-muted-foreground" title={path}>
          {note?.fileName}
        </span>
        {note ? <CopyButton text={note.head + note.body} /> : null}
        {note && preferences.obsidianEnabled ? (
          <ToolbarButton icon={ExternalLink} label={copy.openInObsidian} onClick={() => void openObsidian()} />
        ) : null}
        <ToolbarButton icon={FolderOpen} label={copy.openFile} onClick={onOpenFile} />
      </div>

      {note ? (
        <Document key={note.path} note={note} scroller={scroller} pendingHeading={pendingHeading} />
      ) : loaded && "error" in loaded ? (
        <Failure error={loaded.error} onRetry={retry} onOpenFile={onOpenFile} />
      ) : (
        <Loading />
      )}
    </div>
  );
}

function Document({
  note,
  scroller,
  pendingHeading,
}: {
  note: NoteDocument;
  scroller: RefObject<HTMLDivElement | null>;
  pendingHeading: RefObject<{ path: string; heading: string } | null>;
}) {
  const { openNote } = useReader();
  const { say } = useFolio();
  const article = useRef<HTMLElement>(null);
  const live = useRef(true);
  const [mode, setMode] = useState<"ask" | "text" | "full">(note.body.length > LARGE_NOTE ? "ask" : "full");

  const { title, body } = useMemo(() => splitTitle(note.body), [note.body]);
  const fallbackTitle = useMemo(() => {
    const property = note.properties.find(({ key }) => key === "title")?.value;
    return (typeof property === "string" && property) || note.fileName.replace(/\.(md|markdown)$/i, "");
  }, [note]);

  /** Scroll to an element of this note, by its id or by a heading's text. */
  const goTo = useCallback((id: string) => {
    const find = (value: string) => article.current?.querySelector<HTMLElement>(`#${CSS.escape(value)}`);
    const element = find(id) ?? find(headingId(id));
    if (!element) return;
    const calm = window.matchMedia("(prefers-reduced-motion: reduce)").matches;
    const isLink = element.tagName === "A";
    element.scrollIntoView({ block: isLink ? "center" : "start", behavior: calm ? "auto" : "smooth" });
    if (!isLink) element.tabIndex = -1;
    element.focus({ preventScroll: true });
    element.classList.remove("note-landed");
    void element.offsetWidth; // restart the animation
    element.classList.add("note-landed");
  }, []);

  useEffect(() => {
    live.current = true;
    scroller.current?.scrollTo(0, 0);
    // The keyboard scrolls the note right away.
    scroller.current?.focus({ preventScroll: true });
    const pending = pendingHeading.current;
    pendingHeading.current = null;
    if (pending?.path === note.path) goTo(pending.heading);
    return () => {
      live.current = false;
    };
  }, [goTo, note.path, pendingHeading, scroller]);

  const follow = useCallback(
    async (target: LinkTarget) => {
      if (target.kind === "anchor") goTo(target.id);
      try {
        if (target.kind === "external") await openExternal(target.url);
        if (target.kind === "note") {
          const path = await resolveNoteLink(note.path, target.target);
          if (!live.current) return; // another note was opened meanwhile
          if (!path) say({ tone: "info", text: copy.linkMissing, detail: target.target });
          else if (path !== note.path) {
            pendingHeading.current = target.heading ? { path, heading: target.heading } : null;
            openNote(path);
          } else if (target.heading) goTo(target.heading);
        }
      } catch (err) {
        say({ tone: "error", text: copy.linkError, detail: String(err) });
      }
    },
    [goTo, note.path, openNote, pendingHeading, say],
  );
  const context = useMemo(
    () => ({ notePath: note.path, follow: (target: LinkTarget) => void follow(target) }),
    [note.path, follow],
  );

  return (
    <NoteContext value={context}>
      <div className="mx-auto flex max-w-[1080px] justify-center gap-14 px-6 pt-12 pb-32 @2xl:px-12">
        <article ref={article} className="w-full max-w-[44rem] min-w-0">
          <header>
            <div className="note [&_h1]:text-[2.125rem] [&_h1]:leading-[1.2] [&_h1]:tracking-tight">
              <NoteBoundary text={title ?? ""}>
                {title ? <NoteMarkdown>{title}</NoteMarkdown> : <h1>{fallbackTitle}</h1>}
              </NoteBoundary>
            </div>
            <Properties properties={note.properties} onFollow={context.follow} />
          </header>
          <div className="mt-8">
            {!body.trim() ? (
              title ? null : <p className="text-muted-foreground italic">{copy.emptyNote}</p>
            ) : mode === "text" ? (
              <PlainText>{body}</PlainText>
            ) : mode === "full" ? (
              <NoteBoundary text={body}>
                <div className="note">
                  <NoteMarkdown>{body}</NoteMarkdown>
                </div>
              </NoteBoundary>
            ) : (
              <Notice title={copy.largeTitle} text={copy.largeText(note.body.length)}>
                <Button onClick={() => setMode("text")}>{copy.largeAsText}</Button>
                <Button variant="outline" onClick={() => setMode("full")}>
                  {copy.largeButton}
                </Button>
              </Notice>
            )}
          </div>
        </article>
        {mode === "full" ? (
          <aside className="sticky top-24 hidden w-56 shrink-0 self-start @5xl:block">
            <Outline article={article} scroller={scroller} onSelect={goTo} />
          </aside>
        ) : null}
      </div>
    </NoteContext>
  );
}

function ToolbarButton({
  icon: Icon,
  label,
  onClick,
  labelled = false,
}: {
  icon: AnimatedIcon;
  label: string;
  onClick: () => void;
  /** Keep the text on narrow windows too. */
  labelled?: boolean;
}) {
  return (
    <AnimateIcon animateOnHover asChild>
      <Button variant="ghost" size="sm" className="shrink-0 text-muted-foreground" title={label} onClick={onClick}>
        <Icon />
        <span className={labelled ? undefined : "sr-only @3xl:not-sr-only"}>{label}</span>
      </Button>
    </AnimateIcon>
  );
}

function CopyButton({ text }: { text: string }) {
  const { say, playSound } = useFolio();
  const [copied, setCopied] = useState(false);

  useEffect(() => {
    if (!copied) return;
    const timer = window.setTimeout(() => setCopied(false), 2000);
    return () => window.clearTimeout(timer);
  }, [copied]);

  async function copyText() {
    try {
      await navigator.clipboard.writeText(text);
      playSound("click");
      setCopied(true);
    } catch (err) {
      say({ tone: "error", text: copy.copyError, detail: String(err) });
    }
  }

  return (
    <>
      <ToolbarButton
        icon={copied ? Check : Copy}
        label={copied ? copy.copied : copy.copyMarkdown}
        onClick={() => void copyText()}
      />
      <span role="status" className="sr-only">
        {copied ? copy.copied : ""}
      </span>
    </>
  );
}

function Notice({
  title,
  text,
  detail,
  children,
}: {
  title: string;
  text: string;
  detail?: string;
  children: ReactNode;
}) {
  return (
    <div className="flex flex-col items-center rounded-2xl border border-dashed bg-card/40 px-8 py-12 text-center">
      <h2 className="font-heading text-2xl font-medium tracking-tight">{title}</h2>
      <p className="mt-2 max-w-md text-pretty text-muted-foreground">{text}</p>
      {detail ? <p className="mt-2 max-w-md font-mono text-xs break-all text-muted-foreground">{detail}</p> : null}
      <div className="mt-6 flex flex-wrap justify-center gap-2">{children}</div>
    </div>
  );
}

function Failure({
  error,
  onRetry,
  onOpenFile,
}: {
  error: unknown;
  onRetry: () => void;
  onOpenFile: () => void;
}) {
  const { title, text, detail } = noteErrorCopy(error);
  return (
    <div role="alert" className="mx-auto max-w-2xl px-6 pt-24">
      <FileQuestion className="mx-auto mb-5 size-9 text-muted-foreground" strokeWidth={1.5} aria-hidden="true" />
      <Notice title={title} text={text} detail={detail}>
        <Button onClick={onOpenFile}>{copy.openFile}</Button>
        <Button variant="outline" onClick={onRetry}>
          {copy.retry}
        </Button>
      </Notice>
    </div>
  );
}

/** Appears only when a note takes a moment, so quick ones do not flash. */
function Loading() {
  return (
    <div
      role="status"
      className="mx-auto flex max-w-[44rem] animate-in flex-col gap-4 px-6 pt-12 fill-mode-both delay-200 fade-in"
    >
      <span className="sr-only">{copy.loadingNote}</span>
      <Skeleton className="h-10 w-4/5" />
      <Skeleton className="mb-6 h-24 w-full" />
      {["w-full", "w-11/12", "w-full", "w-3/4"].map((width, index) => (
        <Skeleton key={index} className={`h-4 ${width}`} />
      ))}
    </div>
  );
}
