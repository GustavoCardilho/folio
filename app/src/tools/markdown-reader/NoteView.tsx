import { useCallback, useEffect, useMemo, useRef, useState, type ReactNode, type RefObject } from "react";
import { FileQuestion, Maximize2, MessageCircle } from "lucide-react";
import { AnimateIcon } from "@animate-ui/react/icons";

import { openExternal, openInObsidian, readNote, resolveNoteLink } from "@/api";
import { ArrowLeft } from "@/components/animate-ui/icons/arrow-left";
import { Check } from "@/components/animate-ui/icons/check";
import { Copy } from "@/components/animate-ui/icons/copy";
import { ExternalLink } from "@/components/animate-ui/icons/external-link";
import { FolderOpen } from "@/components/animate-ui/icons/folder-open";
import { X } from "@/components/animate-ui/icons/x";
import { Button } from "@/components/ui/button";
import { Skeleton } from "@/components/ui/skeleton";
import { useFolio } from "@/folio/folio";
import { cn } from "@/lib/utils";
import { usePreferences } from "@/settings/preferences";
import type { AnimatedIcon } from "@/tools/types";
import { copy, noteErrorCopy } from "./copy";
import type { LinkTarget } from "./links";
import { NoteBlocks, NoteBoundary, PlainText } from "./NoteBody";
import { NoteContext } from "./note-context";
import { Outline } from "./Outline";
import { startParsing, type ParseState } from "./parse-client";
import { Properties } from "./Properties";
import { headingId } from "./text";
import type { NoteDocument } from "./types";

/** A note still parsing after this long offers its plain text meanwhile. */
const OFFER_TEXT_MS = 1500;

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

/**
 * Parses the note away from the UI thread and adds it to the page piece by
 * piece. Leaving the note, or asking for its text, terminates the worker.
 */
function useParsed(markdown: string, enabled: boolean): ParseState {
  const [state, setState] = useState<ParseState>({ status: "parsing" });
  const job = useRef<ReturnType<typeof startParsing> | null>(null);

  useEffect(() => {
    if (!enabled) return;
    setState({ status: "parsing" });
    const current = startParsing(markdown, setState);
    job.current = current;
    return current.cancel;
  }, [markdown, enabled]);

  // The next piece is asked for once this one is on the page, so rendering
  // sets the pace and the window answers in between.
  useEffect(() => {
    if (state.status !== "ready" || state.complete) return;
    const timer = window.setTimeout(() => job.current?.next());
    return () => window.clearTimeout(timer);
  }, [state]);

  return state;
}

export interface NoteViewProps {
  path: string;
  /** Full page (clears SidebarTrigger) or inside the resizable side panel. */
  variant?: "page" | "panel";
  /** Follow a link to another note, staying in the same surface (page or panel). */
  onNavigate: (path: string) => void;
  /** Return to the previous note in this view's own history. */
  goBack?: (() => void) | null;
  /** Full-page mode: return to the notes library. */
  onBackToLibrary?: () => void;
  /** Full-page mode: pick another Markdown file from disk. */
  onOpenFile?: () => void;
  /** Panel mode: attach this note and open the Folio chat. */
  onAskFolio?: () => void;
  /** Panel mode: promote the note to the full-page Markdown reader. */
  onExpandFullScreen?: () => void;
  /** Panel mode: close the side panel. */
  onClose?: () => void;
}

/** One open note: works identically as a full page and inside the side panel. */
export function NoteView({
  path,
  variant = "page",
  onNavigate,
  goBack,
  onBackToLibrary,
  onOpenFile,
  onAskFolio,
  onExpandFullScreen,
  onClose,
}: NoteViewProps) {
  const { loaded, retry } = useNote(path);
  const { say } = useFolio();
  const { preferences } = usePreferences();
  const scroller = useRef<HTMLDivElement>(null);
  /** The part of the next note a `[[note#heading]]` link asked for. */
  const pendingHeading = useRef<{ path: string; heading: string } | null>(null);
  const note = loaded && "note" in loaded ? loaded.note : null;
  const isPanel = variant === "panel";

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
      data-note-variant={variant}
      tabIndex={-1}
      className={cn("@container overflow-y-auto outline-none", isPanel ? "h-full" : "h-svh")}
    >
      <div
        className={cn(
          "sticky top-0 z-10 flex h-13 items-center gap-1 border-b border-border/60 bg-background pr-3",
          isPanel ? "pl-3" : "pl-12",
        )}
      >
        {!isPanel && onBackToLibrary ? (
          <ToolbarButton icon={ArrowLeft} label={copy.backToNotes} onClick={onBackToLibrary} labelled />
        ) : null}
        {goBack ? (
          isPanel ? (
            <ToolbarButton icon={ArrowLeft} label={copy.back} onClick={goBack} />
          ) : (
            <Button variant="ghost" size="sm" className="shrink-0 text-muted-foreground" title={copy.backHint} onClick={goBack}>
              {copy.back}
            </Button>
          )
        ) : null}
        <span className="min-w-0 flex-1 truncate px-2 text-[13px] text-muted-foreground" title={path}>
          {note?.fileName}
        </span>
        {note ? <CopyButton text={note.head + note.body} /> : null}
        {onAskFolio ? (
          <Button
            type="button"
            variant="ghost"
            size="sm"
            data-testid="panel-ask-folio"
            className="shrink-0 text-primary hover:bg-primary/10 hover:text-primary"
            title="Perguntar ao Folio sobre esta nota"
            aria-label="Perguntar ao Folio"
            onClick={onAskFolio}
          >
            <MessageCircle className="size-4" />
            <span className="sr-only @lg:not-sr-only">Perguntar ao Folio</span>
          </Button>
        ) : null}
        {note && preferences.obsidianEnabled ? (
          <ToolbarButton icon={ExternalLink} label={copy.openInObsidian} onClick={() => void openObsidian()} />
        ) : null}
        {!isPanel && onOpenFile ? (
          <ToolbarButton icon={FolderOpen} label={copy.openFile} onClick={onOpenFile} />
        ) : null}
        {isPanel && onExpandFullScreen ? (
          <Button
            type="button"
            variant="ghost"
            size="sm"
            className="shrink-0 text-muted-foreground"
            title={copy.openFullScreen}
            aria-label={copy.openFullScreen}
            onClick={onExpandFullScreen}
          >
            <Maximize2 />
            <span className="sr-only @3xl:not-sr-only">{copy.openFullScreen}</span>
          </Button>
        ) : null}
        {isPanel && onClose ? (
          <AnimateIcon animateOnHover asChild>
            <Button
              type="button"
              variant="ghost"
              size="icon-sm"
              className="shrink-0 text-muted-foreground"
              aria-label={copy.closePanel}
              title={`${copy.closePanel} (Esc)`}
              onClick={onClose}
            >
              <X />
            </Button>
          </AnimateIcon>
        ) : null}
      </div>

      {note ? (
        <Document
          key={note.path}
          note={note}
          isPanel={isPanel}
          scroller={scroller}
          pendingHeading={pendingHeading}
          onNavigate={onNavigate}
        />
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
  isPanel,
  scroller,
  pendingHeading,
  onNavigate,
}: {
  note: NoteDocument;
  isPanel: boolean;
  scroller: RefObject<HTMLDivElement | null>;
  pendingHeading: RefObject<{ path: string; heading: string } | null>;
  onNavigate: (path: string) => void;
}) {
  const { say } = useFolio();
  const article = useRef<HTMLElement>(null);
  const live = useRef(true);
  const [asText, setAsText] = useState(false);
  const parsed = useParsed(note.body, !asText);
  const page = !asText && parsed.status === "ready" ? parsed : null;
  /** Where to go as soon as that part of the note is on the page. */
  const awaited = useRef<string[] | null>(null);
  const fallbackTitle = useMemo(() => {
    const property = note.properties.find(({ key }) => key === "title")?.value;
    return (typeof property === "string" && property) || note.fileName.replace(/\.(md|markdown)$/i, "");
  }, [note]);

  /** Scroll to the first of these ids, or heading texts, that is on the page. */
  const show = useCallback((ids: string[]): boolean => {
    const find = (value: string) => article.current?.querySelector<HTMLElement>(`#${CSS.escape(value)}`);
    const element = ids.flatMap((id) => find(id) ?? find(headingId(id)) ?? [])[0];
    if (!element) return false;
    const calm = window.matchMedia("(prefers-reduced-motion: reduce)").matches;
    const isLink = element.tagName === "A";
    // Gliding helps to see where the page went, but not across a whole book.
    const far = Math.abs(element.getBoundingClientRect().top) > 4 * window.innerHeight;
    element.scrollIntoView({ block: isLink ? "center" : "start", behavior: calm || far ? "auto" : "smooth" });
    if (!isLink) element.tabIndex = -1;
    element.focus({ preventScroll: true });
    element.classList.remove("note-landed");
    void element.offsetWidth; // restart the animation
    element.classList.add("note-landed");
    return true;
  }, []);
  const goTo = useCallback(
    (...ids: string[]) => {
      awaited.current = show(ids) ? null : ids;
    },
    [show],
  );

  useEffect(() => {
    if (!page || !awaited.current) return;
    if (show(awaited.current) || page.complete) awaited.current = null;
  }, [page, show]);

  useEffect(() => {
    live.current = true;
    scroller.current?.scrollTo(0, 0);
    // The keyboard scrolls the note right away.
    scroller.current?.focus({ preventScroll: true });
    const pending = pendingHeading.current;
    pendingHeading.current = null;
    if (pending?.path === note.path) awaited.current = [pending.heading];
    // Scrolling by hand means the reader no longer waits for that part.
    const root = scroller.current;
    const forget = () => (awaited.current = null);
    root?.addEventListener("wheel", forget, { passive: true });
    return () => {
      live.current = false;
      root?.removeEventListener("wheel", forget);
    };
  }, [note.path, pendingHeading, scroller]);

  const follow = useCallback(
    async (target: LinkTarget) => {
      if (target.kind === "anchor") goTo(...(target.raw ? [target.raw, target.id] : [target.id]));
      try {
        if (target.kind === "external") await openExternal(target.url);
        if (target.kind === "note") {
          const path = await resolveNoteLink(note.path, target.target);
          if (!live.current) return; // another note was opened meanwhile
          if (!path) say({ tone: "info", text: copy.linkMissing, detail: target.target });
          else if (path !== note.path) {
            pendingHeading.current = target.heading ? { path, heading: target.heading } : null;
            onNavigate(path);
          } else if (target.heading) goTo(target.heading);
        }
      } catch (err) {
        say({ tone: "error", text: copy.linkError, detail: String(err) });
      }
    },
    [goTo, note.path, onNavigate, pendingHeading, say],
  );
  const context = useMemo(
    () => ({ notePath: note.path, follow: (target: LinkTarget) => void follow(target) }),
    [note.path, follow],
  );

  // The body's own title wins; a different one in the properties is still shown there.
  const heading = page?.title ? page.headings[0]?.text : undefined;
  const shownTitle = page ? (heading ?? fallbackTitle) : null;

  const plain = (title: string) => (
    <>
      <TextNotice title={title} onShowPage={asText ? () => setAsText(false) : undefined} />
      <PlainText>{note.body}</PlainText>
    </>
  );

  return (
    <NoteContext value={context}>
      <div
        className={cn(
          "mx-auto flex max-w-[1080px] justify-center gap-14",
          isPanel ? "px-5 pt-8 pb-20 @2xl:px-10" : "px-6 pt-12 pb-32 @2xl:px-12",
        )}
      >
        <article ref={article} aria-busy={!asText && parsed.status === "parsing"} className="w-full max-w-[44rem] min-w-0">
          <header>
            <div className="note [&_h1]:text-[2.125rem] [&_h1]:leading-[1.2] [&_h1]:tracking-tight">
              <NoteBoundary fallback={<h1>{fallbackTitle}</h1>}>
                {page?.title ? <NoteBlocks blocks={[page.title]} /> : <h1>{fallbackTitle}</h1>}
              </NoteBoundary>
            </div>
            <Properties properties={note.properties} title={shownTitle} onFollow={context.follow} />
          </header>
          <div className="mt-8">
            {!note.body.trim() ? (
              <p className="text-muted-foreground italic">{copy.emptyNote}</p>
            ) : asText ? (
              plain(copy.plainText)
            ) : parsed.status === "failed" ? (
              plain(parsed.reason === "slow" ? copy.slowTitle : copy.renderErrorTitle)
            ) : parsed.status === "ready" ? (
              <NoteBoundary fallback={plain(copy.renderErrorTitle)}>
                <div className="note">
                  {parsed.chunks.map((blocks, index) => (
                    <NoteBlocks key={index} blocks={blocks} />
                  ))}
                </div>
              </NoteBoundary>
            ) : (
              <Parsing onShowText={() => setAsText(true)} />
            )}
          </div>
        </article>
        {/* Always there, so the text does not move when the outline arrives. */}
        <aside className="sticky top-24 hidden w-56 shrink-0 self-start @5xl:block">
          {page ? <Outline headings={page.headings} article={article} scroller={scroller} onSelect={goTo} /> : null}
        </aside>
      </div>
    </NoteContext>
  );
}

/** Says why the plain text is there, above it. */
function TextNotice({ title, onShowPage }: { title: string; onShowPage?: () => void }) {
  return (
    <div role="status" className="mb-6 flex flex-wrap items-center gap-x-4 gap-y-2 rounded-lg bg-muted/60 px-4 py-3 text-sm">
      <p className="min-w-0 flex-1">
        {title}
        {onShowPage ? null : <span className="block text-muted-foreground">{copy.renderErrorText}</span>}
      </p>
      {onShowPage ? (
        <Button variant="outline" size="sm" onClick={onShowPage}>
          {copy.showPage}
        </Button>
      ) : null}
    </div>
  );
}

/** While the note is parsed: nothing at first, then its shape, then a way out. */
function Parsing({ onShowText }: { onShowText: () => void }) {
  const [slow, setSlow] = useState(false);
  useEffect(() => {
    const timer = window.setTimeout(() => setSlow(true), OFFER_TEXT_MS);
    return () => window.clearTimeout(timer);
  }, []);
  return (
    <div>
      <div role="status">
        {slow ? (
          <div className="mb-6 flex flex-wrap items-center gap-x-4 gap-y-2 rounded-lg bg-muted/60 px-4 py-3 text-sm">
            <p className="min-w-0 flex-1">{copy.parsingSlowly}</p>
            <Button variant="outline" size="sm" onClick={onShowText}>
              {copy.showText}
            </Button>
          </div>
        ) : null}
      </div>
      <TextSkeleton />
    </div>
  );
}

function TextSkeleton() {
  return (
    <div aria-hidden="true" className="flex animate-in flex-col gap-4 fill-mode-both delay-200 fade-in">
      {["w-full", "w-11/12", "w-full", "w-3/4"].map((width, index) => (
        <Skeleton key={index} className={`h-4 ${width}`} />
      ))}
    </div>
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
  onOpenFile?: () => void;
}) {
  const { title, text, detail } = noteErrorCopy(error);
  return (
    <div role="alert" className="mx-auto max-w-2xl px-6 pt-24">
      <FileQuestion className="mx-auto mb-5 size-9 text-muted-foreground" strokeWidth={1.5} aria-hidden="true" />
      <Notice title={title} text={text} detail={detail}>
        {onOpenFile ? <Button onClick={onOpenFile}>{copy.openFile}</Button> : null}
        <Button variant={onOpenFile ? "outline" : "default"} onClick={onRetry}>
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
      <TextSkeleton />
    </div>
  );
}
