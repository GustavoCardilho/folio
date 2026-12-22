import { useContext, useEffect, useRef, useState } from "react";
import { ImageOff } from "lucide-react";

import { readNoteImage } from "@/api";
import { cn } from "@/lib/utils";
import { copy } from "./copy";
import { classifyImage, decode, imageType } from "./links";
import { NoteContext } from "./note-context";

/** How far below the window an image starts to load. */
const LOAD_MARGIN = "800px";

type State = { status: "loading" } | { status: "ready"; url: string } | { status: "missing" };

/**
 * An image from disk, fetched through Rust when it comes near the window.
 * Only phrasing elements here: an image may sit inside a paragraph.
 */
export function NoteImage({ src, alt, width }: { src?: string; alt?: string; width?: string | number }) {
  const target = classifyImage(src ?? "");
  const style = width ? { width: `${Number.parseInt(String(width), 10)}px` } : undefined;
  if (target.kind === "remote") return <Placeholder text={copy.imageRemote} alt={alt} />;
  if (target.kind === "data") return <img src={target.url} alt={alt || copy.figure} style={style} />;
  return <FileImage target={target.target} alt={alt} style={style} />;
}

function FileImage({ target, alt, style }: { target: string; alt?: string; style?: { width: string } }) {
  const { notePath } = useContext(NoteContext);
  const [near, setNear] = useState(false);
  const [state, setState] = useState<State>({ status: "loading" });
  const placeholder = useRef<HTMLSpanElement>(null);

  useEffect(() => {
    if (!placeholder.current) return;
    const observer = new IntersectionObserver(
      (entries) => entries.some((entry) => entry.isIntersecting) && setNear(true),
      { root: placeholder.current.closest("[data-note-scroll]"), rootMargin: LOAD_MARGIN },
    );
    observer.observe(placeholder.current);
    return () => observer.disconnect();
  }, []);

  useEffect(() => {
    if (!near) return;
    let live = true;
    let url: string | null = null;
    loadImage(notePath, target)
      .then((blob) => {
        if (!live) return;
        url = URL.createObjectURL(blob);
        setState({ status: "ready", url });
      })
      .catch(() => live && setState({ status: "missing" }));
    return () => {
      live = false;
      if (url) URL.revokeObjectURL(url);
    };
  }, [near, notePath, target]);

  if (state.status === "missing") return <Placeholder text={copy.imageMissing} alt={alt} />;
  if (state.status === "ready") {
    return (
      <img src={state.url} alt={alt || copy.figure} style={style} onError={() => setState({ status: "missing" })} />
    );
  }
  return <span ref={placeholder} role="img" aria-label={copy.imageLoading} className="note-image-loading" />;
}

/** Wiki targets are plain paths and Markdown ones are encoded: try as written, then decoded. */
async function loadImage(notePath: string, target: string): Promise<Blob> {
  const type = imageType(target) ?? undefined;
  const decoded = decode(target);
  const bytes = await readNoteImage(notePath, target).catch((err) => {
    if (decoded === target) throw err;
    return readNoteImage(notePath, decoded);
  });
  return new Blob([bytes], { type });
}

function Placeholder({ text, alt }: { text: string; alt?: string }) {
  return (
    <span
      className={cn(
        "flex min-h-28 w-full flex-col items-center justify-center gap-2 rounded-lg border border-dashed",
        "bg-muted/40 px-6 py-6 text-center text-sm text-muted-foreground",
      )}
    >
      <ImageOff className="size-5 opacity-70" aria-hidden="true" />
      <span>{text}</span>
      {alt ? <span className="italic">{alt}</span> : null}
    </span>
  );
}
