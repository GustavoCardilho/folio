import type { Element, ElementContent, Root, RootContent } from "hast";
import remarkGfm from "remark-gfm";
import remarkParse from "remark-parse";
import remarkRehype from "remark-rehype";
import { unified } from "unified";

import { copy } from "./copy";
import { remarkFolio } from "./remark-folio";

/*
 * Markdown → a tree of elements, as plain data. Runs in `note.worker.ts`, so
 * a note that is slow to parse never holds the window. The page turns the
 * tree into React elements (`NoteBody.tsx`); no step produces HTML.
 */

export interface NoteHeading {
  id: string;
  text: string;
  level: number;
}

export interface ParsedNote {
  /** The `# Title` the note starts with, shown above the properties. */
  title: Element | null;
  headings: NoteHeading[];
  /** The rest, in pieces of similar size to be shown one after the other. */
  chunks: ElementContent[][];
}

/** Elements and texts per piece: small enough to render within a few frames. */
const CHUNK_NODES = 800;
/**
 * Beyond these, the browser itself takes seconds to lay the note out, and
 * that cannot be interrupted or moved elsewhere.
 */
const MAX_BLOCK_NODES = 40_000;
const MAX_DEPTH = 150;

const processor = unified()
  .use(remarkParse)
  // Folio writes `5~10` as it is; only `~~two~~` tildes strike text through.
  .use(remarkGfm, { singleTilde: false })
  .use(remarkFolio)
  .use(remarkRehype, {
    clobberPrefix: "nota-",
    footnoteLabel: copy.footnotes,
    footnoteLabelProperties: {},
    footnoteBackLabel: copy.footnoteBack,
  });

export function toTree(markdown: string): Root {
  const tree = processor.runSync(processor.parse(markdown), { value: markdown } as never) as Root;
  // The numbered footnotes are added last; the ones without a mark go after them.
  const loose = tree.children.findIndex((node) => node.type === "element" && "dataLooseFootnotes" in node.properties);
  if (loose !== -1) tree.children.push(...tree.children.splice(loose, 1));
  return tree;
}

/** Throws when the note is too complex to show as a page. */
export function parseNote(markdown: string): ParsedNote {
  const blocks = toTree(markdown).children.filter(isContent);
  const first = blocks[0];
  const title = first?.type === "element" && first.tagName === "h1" ? first : null;

  const headings: NoteHeading[] = [];
  const chunks: ElementContent[][] = [];
  let room = 0;
  for (const block of blocks) {
    const nodes = measure(block, headings, 0);
    if (nodes > MAX_BLOCK_NODES) throw new Error("block too large");
    if (block === title) continue;
    if (room < nodes || chunks.length === 0) {
      chunks.push([]);
      room = CHUNK_NODES;
    }
    chunks.at(-1)!.push(block);
    room -= nodes;
  }
  return { title, headings, chunks };
}

function isContent(node: RootContent): node is ElementContent {
  return node.type === "element" || (node.type === "text" && node.value.trim() !== "");
}

/** Counts a block's nodes, collecting its headings and dropping what the page does not use. */
function measure(node: ElementContent, headings: NoteHeading[], depth: number): number {
  if (depth > MAX_DEPTH) throw new Error("nested too deeply");
  delete node.position;
  if (node.type !== "element") return 1;
  const id = node.properties.id;
  if (/^h[1-4]$/.test(node.tagName) && typeof id === "string" && id.startsWith("s-")) {
    headings.push({ id, text: textOf(node).trim(), level: Number(node.tagName[1]) });
  }
  let count = 1;
  for (const child of node.children) count += measure(child, headings, depth + 1);
  return count;
}

function textOf(node: ElementContent): string {
  if (node.type === "text") return node.value;
  return node.type === "element" ? node.children.map(textOf).join("") : "";
}
