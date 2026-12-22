import { Component, memo, useContext, type ComponentProps, type ReactNode } from "react";
import ReactMarkdown, { type Components, type Options } from "react-markdown";
import remarkGfm from "remark-gfm";

import { copy } from "./copy";
import { classifyLink, classifyWikiLink } from "./links";
import { NoteContext } from "./note-context";
import { NoteImage } from "./NoteImage";
import { remarkFolio } from "./remark-folio";
import "./note.css";

const PLUGINS: Options["remarkPlugins"] = [remarkGfm, remarkFolio];

const REHYPE: Options["remarkRehypeOptions"] = {
  clobberPrefix: "nota-",
  footnoteLabel: copy.footnotes,
  footnoteLabelProperties: {},
  footnoteBackLabel: copy.footnoteBack,
};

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
  a: ({ node: _node, ...props }) => <NoteLink {...props} />,
  img: ({ src, alt, width }) => <NoteImage src={typeof src === "string" ? src : undefined} alt={alt} width={width} />,
  // Focusable, so the keyboard can scroll them sideways.
  table: ({ node: _node, ...props }) => (
    <div className="note-table" role="region" aria-label={copy.table} tabIndex={0}>
      <table {...props} />
    </div>
  ),
  pre: ({ node: _node, ...props }) => <pre role="region" aria-label={copy.code} tabIndex={0} {...props} />,
};

/**
 * Markdown as React elements, never as HTML. URLs pass through untouched
 * because none reaches the page: links and images go through the components above.
 */
export const NoteMarkdown = memo(function NoteMarkdown({ children }: { children: string }) {
  return (
    <ReactMarkdown
      remarkPlugins={PLUGINS}
      remarkRehypeOptions={REHYPE}
      components={COMPONENTS}
      urlTransform={(url) => url}
    >
      {children}
    </ReactMarkdown>
  );
});

/** The note as it was written. */
export function PlainText({ children }: { children: string }) {
  return (
    <pre className="font-mono text-[13px] leading-relaxed break-words whitespace-pre-wrap select-text">{children}</pre>
  );
}

/** Shows the plain text if a note cannot be rendered (absurdly deep nesting, for one). */
export class NoteBoundary extends Component<{ text: string; children: ReactNode }, { failed: boolean }> {
  state = { failed: false };

  static getDerivedStateFromError() {
    return { failed: true };
  }

  render() {
    if (!this.state.failed) return this.props.children;
    return (
      <div>
        <p className="font-medium">{copy.renderErrorTitle}</p>
        <p className="mt-1 text-sm text-muted-foreground">{copy.renderErrorText}</p>
        <div className="mt-6">
          <PlainText>{this.props.text}</PlainText>
        </div>
      </div>
    );
  }
}
