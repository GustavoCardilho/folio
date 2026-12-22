import { Component, memo, useContext, useMemo, type ComponentProps, type ReactNode } from "react";
import type { ElementContent } from "hast";
import type { Components } from "hast-util-to-jsx-runtime";

import { copy } from "./copy";
import { classifyLink, classifyWikiLink } from "./links";
import { NoteContext } from "./note-context";
import { NoteImage } from "./NoteImage";
import { renderTree } from "./render";
import "./note.css";

/**
 * No `href` for links that leave the note: the webview's own menu and middle
 * click would replace the app with the page. `NoteLink` decides what each does.
 */
function NoteLink({
  href,
  children,
  "data-wiki": wiki,
  ...props
}: ComponentProps<"a"> & { "data-wiki"?: string }) {
  const { follow } = useContext(NoteContext);
  const target = wiki === undefined ? classifyLink(href) : classifyWikiLink(wiki);
  if (target.kind === "none") return <span>{children}</span>;

  const activate = () => follow(target);
  if (target.kind === "anchor") {
    return (
      <a
        {...props}
        href={`#${encodeURIComponent(target.id)}`}
        onClick={(event) => {
          event.preventDefault();
          activate();
        }}
      >
        {children}
      </a>
    );
  }
  return (
    <a
      role="link"
      tabIndex={0}
      title={target.kind === "external" ? target.url : target.target}
      onClick={activate}
      onKeyDown={(event) => {
        if (event.key === "Enter") activate();
      }}
    >
      {children}
    </a>
  );
}

const COMPONENTS: Components = {
  a: NoteLink,
  img: ({ src, alt, width }) => <NoteImage src={typeof src === "string" ? src : undefined} alt={alt} width={width} />,
  // Focusable, so the keyboard can scroll them sideways.
  table: (props) => (
    <div className="note-table" role="region" aria-label={copy.table} tabIndex={0}>
      <table {...props} />
    </div>
  ),
  pre: (props) => <pre role="region" aria-label={copy.code} tabIndex={0} {...props} />,
};

/**
 * A piece of a note as React elements, never as HTML. URLs come here
 * untouched because none reaches the page: links and images go through the
 * components above. Pieces do not change, so adding one renders only that one.
 */
export const NoteBlocks = memo(function NoteBlocks({ blocks }: { blocks: ElementContent[] }) {
  return renderTree({ type: "root", children: blocks }, COMPONENTS);
});

/** Characters per piece of plain text; the browser skips the pieces out of view. */
const TEXT_PIECE = 20_000;

/** The note as it was written. */
export function PlainText({ children }: { children: string }) {
  const pieces = useMemo(() => {
    const found: string[] = [];
    for (let start = 0; start < children.length; ) {
      const lineEnd = children.indexOf("\n", start + TEXT_PIECE);
      const end = lineEnd === -1 ? children.length : lineEnd + 1;
      found.push(children.slice(start, end));
      start = end;
    }
    return found;
  }, [children]);
  return (
    <div className="font-mono text-[13px] leading-relaxed break-words whitespace-pre-wrap select-text">
      {pieces.map((piece, index) => (
        <div key={index} className="[contain-intrinsic-size:auto_100rem] [content-visibility:auto]">
          {piece}
        </div>
      ))}
    </div>
  );
}

/** Shows `fallback` if a note cannot be rendered. */
export class NoteBoundary extends Component<{ fallback: ReactNode; children: ReactNode }, { failed: boolean }> {
  state = { failed: false };

  static getDerivedStateFromError() {
    return { failed: true };
  }

  render() {
    return this.state.failed ? this.props.fallback : this.props.children;
  }
}
