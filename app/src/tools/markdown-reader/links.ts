/** Where a link in a note leads. Only these kinds do something when clicked. */
export type LinkTarget =
  | { kind: "external"; url: string }
  /** `raw` is the id as written, when decoding changed it: footnotes keep theirs encoded. */
  | { kind: "anchor"; id: string; raw?: string }
  | { kind: "note"; target: string; heading: string | null }
  | { kind: "none" };

export const isNotePath = (path: string) => /\.(md|markdown)$/i.test(path);

const NONE: LinkTarget = { kind: "none" };

export function decode(text: string): string {
  try {
    return decodeURIComponent(text);
  } catch {
    return text;
  }
}

/** Reads a Markdown link's destination. Rust checks again before opening anything. */
export function classifyLink(href: string | undefined): LinkTarget {
  const url = href?.trim() ?? "";
  if (!url || /^[\\/]{2}/.test(url)) return NONE;
  if (url.startsWith("#")) {
    const raw = url.slice(1);
    const id = decode(raw);
    if (!raw) return NONE;
    return raw === id ? { kind: "anchor", id } : { kind: "anchor", id, raw };
  }
  // One letter before the colon is a Windows drive, not a scheme.
  if (/^[a-z][a-z\d+.-]+:/i.test(url)) {
    return /^(https?|mailto):/i.test(url) ? { kind: "external", url } : NONE;
  }
  const [path, heading] = splitHeading(url);
  const target = decode(path);
  const name = target.split(/[\\/]/).at(-1) ?? "";
  const isNote = isNotePath(name) || (name !== "" && !name.includes("."));
  return isNote ? { kind: "note", target, heading: heading === null ? null : decode(heading) } : NONE;
}

/** Reads the target of `[[note#heading]]`. Unlike a URL, it is not encoded and may have dots. */
export function classifyWikiLink(target: string): LinkTarget {
  const [path, heading] = splitHeading(target.trim());
  if (path) return { kind: "note", target: path, heading };
  return heading ? { kind: "anchor", id: heading } : NONE;
}

function splitHeading(target: string): [path: string, heading: string | null] {
  const hash = target.indexOf("#");
  return hash === -1 ? [target, null] : [target.slice(0, hash), target.slice(hash + 1) || null];
}

export type ImageTarget = { kind: "file"; target: string } | { kind: "data"; url: string } | { kind: "remote" };

const IMAGE_TYPES: Record<string, string> = {
  png: "image/png",
  jpg: "image/jpeg",
  jpeg: "image/jpeg",
  gif: "image/gif",
  webp: "image/webp",
  bmp: "image/bmp",
  avif: "image/avif",
  svg: "image/svg+xml",
};

export function imageType(target: string): string | null {
  return IMAGE_TYPES[/\.([a-z]+)$/i.exec(target)?.[1].toLowerCase() ?? ""] ?? null;
}

/** Reads an image's destination: a file for Rust to fetch, an inline image, or a remote one. */
export function classifyImage(src: string): ImageTarget {
  if (/^data:image\/(png|jpeg|gif|webp);base64,/i.test(src)) return { kind: "data", url: src };
  if (/^[a-z][a-z\d+.-]+:/i.test(src) || /^[\\/]{2}/.test(src)) return { kind: "remote" };
  return { kind: "file", target: src };
}
