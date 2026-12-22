import type { Root } from "mdast";
import type { Extension as FromMarkdownExtension } from "mdast-util-from-markdown";
import type { Construct, Extension as SyntaxExtension, State } from "micromark-util-types";
import type { Processor } from "unified";

import { copy } from "./copy";
import { imageType } from "./links";
import { headingId } from "./text";

/**
 * What Folio (and Obsidian) write beyond GFM: wikilinks and embeds, callouts,
 * figures with a caption, aligned paragraphs and `<sub>`/`<sup>`. No HTML is
 * ever interpreted: the few tags Folio writes become nodes of the tree, and
 * every other tag becomes text.
 */
export function remarkFolio(this: Processor) {
  // Wikilinks are read by the tokenizer, which knows about code and escapes:
  // Folio writes a literal `[[1]]` as `\[\[1\]\]`, and the tree has lost that.
  const data = this.data() as {
    micromarkExtensions?: SyntaxExtension[];
    fromMarkdownExtensions?: FromMarkdownExtension[];
  };
  (data.micromarkExtensions ??= []).push(wikiSyntax);
  (data.fromMarkdownExtensions ??= []).push(wikiFromMarkdown);

  return (tree: Root, file: { value: unknown }) => {
    const root = tree as unknown as Node;
    const source = String(file.value);
    const definitions = collect(root, "footnoteDefinition");
    const footnotes = new Set(definitions.map((node) => node.identifier ?? ""));
    transform(root, { source, usedIds: new Set(), footnotes });
    showUnusedDefinitions(root, source);
    showLooseFootnotes(root, definitions);
  };
}

/** The tree as this plugin sees it: mdast plus the nodes it adds. */
interface Node {
  type: string;
  value?: string;
  alt?: string | null;
  /** Of references and definitions; compares equal whatever the case. */
  identifier?: string;
  label?: string | null;
  align?: (string | null)[];
  children?: Node[];
  data?: { hName?: string; hProperties?: Record<string, unknown>; hChildren?: unknown[] };
  position?: { start: { offset?: number }; end: { offset?: number } };
}

interface Context {
  source: string;
  usedIds: Set<string>;
  /** Identifiers of the note's footnotes. */
  footnotes: Set<string>;
}

const text = (value: string): Node => ({ type: "text", value });
const element = (hName: string, children: Node[]): Node => ({ type: "folioElement", children, data: { hName } });

/** Concatenated text of a node; tags are left out. */
function textOf(node: Node): string {
  if (node.type === "html") return "";
  if (node.type === "wikiLink") return (node.data?.hChildren?.[0] as Node | undefined)?.value ?? "";
  return node.value ?? node.children?.map(textOf).join("") ?? "";
}

/** Every node of a type under `node`, in order. */
function collect(node: Node, ...types: string[]): Node[] {
  const found: Node[] = [];
  const visit = (current: Node) => {
    if (types.includes(current.type)) found.push(current);
    current.children?.forEach(visit);
  };
  visit(node);
  return found;
}

function transform(node: Node, context: Context): void {
  if (!node.children) return;

  if (node.type === "heading") {
    const base = headingId(textOf(node));
    let id = base;
    for (let n = 2; context.usedIds.has(id); n += 1) id = `${base}-${n}`;
    context.usedIds.add(id);
    node.data = { ...node.data, hProperties: { id } };
  }

  if (node.type === "table") {
    // Cells beyond the header's columns would be dropped.
    const columns = node.children.reduce((most, row) => Math.max(most, row.children?.length ?? 0), 0);
    node.align = Array.from({ length: columns }, (_, index) => node.align?.[index] ?? null);
  }

  for (const child of node.children) transform(child, context);

  const isBlock = BLOCK_PARENTS.has(node.type);
  node.children = isBlock ? node.children.map((child) => readHtmlBlock(child, context.footnotes)) : pairTags(node.children);

  if (node.type === "blockquote") readCallout(node, context.source);
  if (node.type === "paragraph") readFigure(node);
}

const BLOCK_PARENTS = new Set(["root", "blockquote", "listItem", "footnoteDefinition", "list", "table", "tableRow"]);

/* ------------------------------------------------------------------------ */
/* HTML                                                                      */
/* ------------------------------------------------------------------------ */

function readHtmlBlock(node: Node, footnotes: Set<string>): Node {
  if (node.type !== "html") return node;
  return readAlignedParagraph(node.value ?? "", footnotes) ?? {
    type: "paragraph",
    children: [text(node.value ?? "")],
    data: { hProperties: { dataHtml: "" } },
  };
}

/** `<sub>` and `<sup>` around inline nodes. Unpaired or crossed tags stay as text. */
function pairTags(children: Node[]): Node[] {
  if (!children.some((child) => child.type === "html")) return children;

  const open: { tag: string; before: Node[] }[] = [];
  let current: Node[] = [];
  for (const child of children) {
    if (child.type !== "html") {
      current.push(child);
      continue;
    }
    const [, slash, tag] = /^<(\/?)(sub|sup)>$/.exec(child.value ?? "") ?? [];
    if (tag && !slash) {
      open.push({ tag, before: current });
      current = [];
    } else if (tag && open.at(-1)?.tag === tag) {
      const { before } = open.pop()!;
      before.push(element(tag, current));
      current = before;
    } else {
      current.push(text(child.value ?? ""));
    }
  }
  while (open.length > 0) {
    const { tag, before } = open.pop()!;
    before.push(text(`<${tag}>`), ...current);
    current = before;
  }
  return current;
}

const ENTITIES: Record<string, string> = { "&amp;": "&", "&lt;": "<", "&gt;": ">" };

/**
 * The paragraph Folio writes with "Manter alinhamento": plain inline tags and
 * three entities, see `render_spans_html` in folio-core. Anything else in it
 * means someone else wrote it, and the result is `null`.
 */
function readAlignedParagraph(html: string, footnotes: Set<string>): Node | null {
  const match = /^<p align="(center|right)">([\s\S]*)<\/p>$/.exec(html.trim());
  if (!match) return null;

  const stack: { tag: string; children: Node[] }[] = [{ tag: "p", children: [] }];
  for (const token of match[2].match(/<[^>]*>|[^<]+|</g) ?? []) {
    const { tag, children } = stack.at(-1)!;
    if (!token.startsWith("<")) {
      const value = token.replace(/&(amp|lt|gt);/g, (entity) => ENTITIES[entity]);
      const inCode = stack.some((entry) => entry.tag === "code");
      children.push(...(inCode ? [text(value)] : readFootnoteMarks(value, footnotes)));
    } else if (token === "<br>") {
      children.push({ type: "break" });
    } else if (/^<(code|em|strong|sub|sup)>$/.test(token)) {
      stack.push({ tag: token.slice(1, -1), children: [] });
    } else if (stack.length > 1 && token === `</${tag}>`) {
      stack.pop();
      stack.at(-1)!.children.push(element(tag, children));
    } else {
      return null;
    }
  }
  if (stack.length > 1) return null;
  return { type: "paragraph", children: stack[0].children, data: { hProperties: { dataAlign: match[1] } } };
}

/* ------------------------------------------------------------------------ */
/* Footnotes and definitions                                                 */
/* ------------------------------------------------------------------------ */

/** `[^1]` inside an aligned paragraph, which Markdown itself does not read. */
function readFootnoteMarks(value: string, footnotes: Set<string>): Node[] {
  return value
    .split(/(\[\^[^\s[\]]+\])/)
    .filter(Boolean)
    .map((part) => {
      const label = /^\[\^(.+)\]$/.exec(part)?.[1];
      // Upper case first, like the parser: it folds letters such as "ß" too.
      const identifier = label?.toUpperCase().toLowerCase();
      return identifier && footnotes.has(identifier)
        ? { type: "footnoteReference", identifier, label }
        : text(part);
    });
}

/**
 * Markdown shows only the footnotes the text refers to, and only the first of
 * each label. Folio writes them all, with or without a mark, so the others go
 * at the end under their own heading.
 */
function showLooseFootnotes(root: Node, definitions: Node[]): void {
  if (definitions.length === 0) return;
  const byIdentifier = new Map<string, Node>();
  for (const definition of definitions) {
    const identifier = definition.identifier ?? "";
    if (!byIdentifier.has(identifier)) byIdentifier.set(identifier, definition);
  }

  const shown = new Set<Node>();
  const visit = (node: Node) => {
    if (node.type === "footnoteReference") {
      const definition = byIdentifier.get(node.identifier ?? "");
      if (!definition || shown.has(definition)) return;
      shown.add(definition);
      definition.children?.forEach(visit);
    } else if (node.type !== "footnoteDefinition") {
      node.children?.forEach(visit);
    }
  };
  visit(root);

  const loose: Node[] = [];
  for (const definition of definitions) {
    if (shown.has(definition)) continue;
    shown.add(definition);
    loose.push(definition);
    definition.children?.forEach(visit);
  }
  if (loose.length === 0) return;

  const items = loose.map((definition) => {
    const label = [element("strong", [text(definition.label ?? definition.identifier ?? "")]), text(" ")];
    const [first, ...rest] = definition.children ?? [];
    return element(
      "li",
      first?.type === "paragraph"
        ? [{ ...first, children: [...label, ...(first.children ?? [])] }, ...rest]
        : [{ type: "paragraph", children: label }, ...(definition.children ?? [])],
    );
  });
  const section = element("section", [element("h2", [text(copy.looseFootnotes)]), element("ul", items)]);
  section.data!.hProperties = { dataLooseFootnotes: "" };
  root.children!.push(section);
}

/**
 * `[1]: Smith` in a PDF reads as the definition of a link. When no link uses
 * it, it is text, and stays where it was.
 */
function showUnusedDefinitions(root: Node, source: string): void {
  const used = new Set(collect(root, "linkReference", "imageReference").map((node) => node.identifier));
  const visit = (node: Node) => {
    if (!node.children) return;
    node.children = node.children.map((child) => {
      if (child.type !== "definition") {
        visit(child);
        return child;
      }
      // The first definition of a label is the one links use.
      if (used.delete(child.identifier)) return child;
      const { start, end } = child.position ?? {};
      return { type: "paragraph", children: [text(source.slice(start?.offset, end?.offset))] };
    });
  };
  visit(root);
}

/* ------------------------------------------------------------------------ */
/* Callouts and figures                                                      */
/* ------------------------------------------------------------------------ */

const CALLOUT_TITLES: Record<string, string> = {
  abstract: "Resumo",
  summary: "Resumo",
  tldr: "Resumo",
  note: "Nota",
  info: "Informação",
  tip: "Dica",
  important: "Importante",
  success: "Sucesso",
  question: "Pergunta",
  warning: "Atenção",
  caution: "Cuidado",
  failure: "Falha",
  danger: "Perigo",
  bug: "Problema",
  example: "Exemplo",
  quote: "Citação",
};

/** `> [!type] Title`; with `-` or `+` after the type, it folds. */
function readCallout(quote: Node, source: string): void {
  const [paragraph, ...rest] = quote.children ?? [];
  const first = paragraph?.type === "paragraph" ? paragraph.children?.[0] : undefined;
  if (!paragraph?.children || first?.type !== "text") return;
  const match = /^\[!([\w-]+)\]([+-]?)[ \t]*/.exec(first.value ?? "");
  // `\[!note]` is text that only looks like a callout.
  if (!match || source[first.position?.start.offset ?? 0] !== "[") return;

  const [, rawType, fold] = match;
  const type = rawType.toLowerCase();
  const inline = [text((first.value ?? "").slice(match[0].length)), ...paragraph.children.slice(1)];
  const { head, tail } = splitAtLineEnd(inline);
  const title = head.some((node) => textOf(node).trim())
    ? head
    : [text(CALLOUT_TITLES[type] ?? rawType[0].toUpperCase() + rawType.slice(1))];

  quote.data = {
    hName: fold ? "details" : "aside",
    hProperties: { dataCallout: type, ...(fold === "+" ? { open: true } : {}) },
  };
  quote.children = [
    {
      type: "paragraph",
      children: title,
      data: { hName: fold ? "summary" : "p", hProperties: { dataCalloutTitle: "" } },
    },
    ...(tail.length > 0 ? [{ type: "paragraph", children: tail }] : []),
    ...rest,
  ];
}

function splitAtLineEnd(nodes: Node[]): { head: Node[]; tail: Node[] } {
  for (const [index, node] of nodes.entries()) {
    if (node.type === "break") return { head: nodes.slice(0, index), tail: nodes.slice(index + 1) };
    const at = node.type === "text" ? (node.value ?? "").search(/\r?\n/) : -1;
    if (at === -1) continue;
    const after = (node.value ?? "").slice(at).replace(/^\r?\n/, "");
    return {
      head: [...nodes.slice(0, index), text((node.value ?? "").slice(0, at))],
      tail: [...(after ? [text(after)] : []), ...nodes.slice(index + 1)],
    };
  }
  return { head: nodes, tail: [] };
}

/** An image alone in its paragraph, or followed by its caption in italics. */
function readFigure(paragraph: Node): void {
  const parts = (paragraph.children ?? []).filter((node) => node.type !== "text" || node.value?.trim());
  const [image, caption] = parts;
  if (!image || (image.type !== "image" && image.type !== "wikiEmbed")) return;
  if (parts.length > 2 || (caption && caption.type !== "emphasis")) return;

  paragraph.data = { hName: "figure" };
  paragraph.children = parts;
  if (caption) caption.data = { hName: "figcaption" };
}

/* ------------------------------------------------------------------------ */
/* Wikilinks and embeds                                                      */
/* ------------------------------------------------------------------------ */

declare module "micromark-util-types" {
  interface TokenTypeMap {
    wikiLink: "wikiLink";
  }
}

const BANG = 33;
const OPEN = 91;
const CLOSE = 93;

const wiki: Construct = {
  name: "wikiLink",
  tokenize(effects, ok, nok) {
    let empty = true;

    const start: State = (code) => {
      effects.enter("wikiLink");
      if (code !== BANG) return firstOpen(code);
      effects.consume(code);
      return firstOpen;
    };
    const firstOpen: State = (code) => {
      if (code !== OPEN) return nok(code);
      effects.consume(code);
      return secondOpen;
    };
    const secondOpen: State = (code) => {
      if (code !== OPEN) return nok(code);
      effects.consume(code);
      return inside;
    };
    const inside: State = (code) => {
      // `null` is the end of the text; codes below -2 are line endings.
      if (code === null || code < -2 || code === OPEN) return nok(code);
      if (code === CLOSE) {
        if (empty) return nok(code);
        effects.consume(code);
        return lastClose;
      }
      empty = false;
      effects.consume(code);
      return inside;
    };
    const lastClose: State = (code) => {
      if (code !== CLOSE) return nok(code);
      effects.consume(code);
      effects.exit("wikiLink");
      return ok;
    };
    return start;
  },
};

const wikiSyntax: SyntaxExtension = { text: { [BANG]: wiki, [OPEN]: wiki } };

const wikiFromMarkdown: FromMarkdownExtension = {
  enter: {
    wikiLink(token) {
      this.enter(wikiNode(this.sliceSerialize(token)) as never, token);
    },
  },
  exit: {
    wikiLink(token) {
      this.exit(token);
    },
  },
};

function wikiNode(raw: string): Node {
  const inner = raw.replace(/^!?\[\[|\]\]$/g, "");
  // Inside a table the separator is written `\|`.
  const [target, ...aliases] = inner.split(/\\?\|/).map((part) => part.trim());
  const alias = aliases.at(-1) ?? "";

  if (raw.startsWith("!") && imageType(target)) {
    const width = /^(\d+)(x\d+)?$/.exec(alias)?.[1];
    return {
      type: "wikiEmbed",
      data: { hName: "img", hProperties: { src: target, alt: width ? "" : alias, ...(width ? { width } : {}) } },
    };
  }
  const label = alias || target.replace(/^#/, "").replace("#", " › ");
  return {
    type: "wikiLink",
    data: { hName: "a", hProperties: { dataWiki: target }, hChildren: [{ type: "text", value: label }] },
  };
}
