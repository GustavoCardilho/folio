import {
  memo,
  useDeferredValue,
  useMemo,
  type ComponentProps,
  type ReactNode,
} from "react";
import type { Components } from "hast-util-to-jsx-runtime";
import { BookOpen, FileText } from "lucide-react";

import { openExternal } from "@/api";
import { classifyLink } from "@/tools/markdown-reader/links";
import { NoteBoundary, PlainText } from "@/tools/markdown-reader/NoteBody";
import { toTree } from "@/tools/markdown-reader/parse";
import { renderTree } from "@/tools/markdown-reader/render";
import { parseAbsoluteDocumentPath, splitMarkdownBlocks } from "./chat-logic";
import "./chat-markdown.css";

export interface ChatMarkdownProps {
  markdown: string;
  streaming?: boolean;
  onOpenDocument: (doc: { kind: "pdf" | "note"; path: string }) => void;
  onLinkError?: (detail: string) => void;
}

function childrenToPlainText(children: ReactNode): string | null {
  if (typeof children === "string") return children;
  if (Array.isArray(children) && children.every((c) => typeof c === "string")) {
    return children.join("");
  }
  return null;
}

function createChatComponents(
  onOpenDocument: (doc: { kind: "pdf" | "note"; path: string }) => void,
  onLinkError?: (detail: string) => void,
): Components {
  return {
    a: ({ href, children, ...props }: ComponentProps<"a">) => {
      const doc = href ? parseAbsoluteDocumentPath(href) : null;
      if (doc) {
        return (
          <button
            type="button"
            title={doc.path}
            onClick={() => onOpenDocument({ kind: doc.kind, path: doc.path })}
            className="inline-flex max-w-full items-center gap-1 rounded-md border border-primary/30 bg-primary/[0.08] px-1.5 py-0.5 align-baseline text-xs font-medium text-foreground transition-colors hover:bg-primary/15 focus-visible:ring-2 focus-visible:ring-ring"
          >
            {doc.kind === "pdf" ? (
              <FileText className="size-3 shrink-0 text-primary" aria-hidden="true" />
            ) : (
              <BookOpen className="size-3 shrink-0 text-primary" aria-hidden="true" />
            )}
            <span className="truncate">{children || doc.name}</span>
          </button>
        );
      }

      const target = classifyLink(href);
      if (target.kind !== "external") {
        return <span>{children}</span>;
      }

      const openUrl = () => {
        void openExternal(target.url).catch((err) => {
          onLinkError?.(err instanceof Error ? err.message : String(err));
        });
      };

      return (
        <a
          {...props}
          role="link"
          tabIndex={0}
          title={target.url}
          onClick={(e) => {
            e.preventDefault();
            openUrl();
          }}
          onKeyDown={(e) => {
            if (e.key === "Enter") {
              e.preventDefault();
              openUrl();
            }
          }}
        >
          {children}
        </a>
      );
    },
    // Never fetch remote images or render arbitrary HTML img sources in chat.
    img: ({ alt }) => (
      <span className="inline-block rounded bg-muted px-1.5 py-0.5 text-xs text-muted-foreground">
        {alt?.trim() ? `[Imagem: ${alt.trim()}]` : "[Imagem omitida por segurança]"}
      </span>
    ),
    // Inline absolute PDF/Markdown paths become clickable chips that open in the panel.
    code: ({ children, className, ...props }: ComponentProps<"code">) => {
      const text = !className ? childrenToPlainText(children) : null;
      const doc = text ? parseAbsoluteDocumentPath(text) : null;
      if (doc) {
        return (
          <button
            type="button"
            data-testid="chat-inline-doc-chip"
            title={doc.path}
            onClick={() => onOpenDocument({ kind: doc.kind, path: doc.path })}
            className="inline-flex max-w-full items-center gap-1 rounded-md border border-border bg-background/80 px-1.5 py-0.5 align-baseline font-sans text-xs font-medium text-foreground shadow-2xs transition-colors hover:border-primary/40 hover:bg-primary/[0.08] focus-visible:ring-2 focus-visible:ring-ring"
          >
            {doc.kind === "pdf" ? (
              <FileText className="size-3 shrink-0 text-primary" aria-hidden="true" />
            ) : (
              <BookOpen className="size-3 shrink-0 text-primary" aria-hidden="true" />
            )}
            <span className="truncate">{doc.name}</span>
          </button>
        );
      }
      return (
        <code className={className} {...props}>
          {children}
        </code>
      );
    },
    table: (props) => (
      <div className="chat-md-table" role="region" aria-label="Tabela" tabIndex={0}>
        <table {...props} />
      </div>
    ),
    pre: (props) => <pre role="region" aria-label="Código" tabIndex={0} {...props} />,
  };
}

const MAX_SAFE_BLOCK_CHARS = 30_000;

const MarkdownBlock = memo(function MarkdownBlock({
  source,
  components,
}: {
  source: string;
  components: Components;
}) {
  const rendered = useMemo(() => {
    if (source.length > MAX_SAFE_BLOCK_CHARS) return null;
    try {
      const tree = toTree(source);
      return renderTree(tree, components);
    } catch {
      return null;
    }
  }, [components, source]);

  if (!rendered) {
    return <PlainText>{source}</PlainText>;
  }
  return <div className="chat-md-block [contain-intrinsic-size:auto_4rem] [content-visibility:auto]">{rendered}</div>;
});

/**
 * Renders streamed assistant Markdown using the reader's safe unified/hast
 * pipeline (never HTML, never remote content, links verified through
 * `classifyLink` + `openExternal`). Completed top-level blocks stay memoized so
 * long streaming answers never slow down the page.
 */
export const ChatMarkdown = memo(function ChatMarkdown({
  markdown,
  streaming = false,
  onOpenDocument,
  onLinkError,
}: ChatMarkdownProps) {
  const deferredMarkdown = useDeferredValue(streaming ? markdown : markdown);
  const text = streaming ? deferredMarkdown : markdown;

  const components = useMemo(
    () => createChatComponents(onOpenDocument, onLinkError),
    [onLinkError, onOpenDocument],
  );

  const { stable, tail } = useMemo(() => splitMarkdownBlocks(text), [text]);

  return (
    <NoteBoundary fallback={<PlainText>{markdown}</PlainText>}>
      <div className="chat-md flex flex-col gap-2">
        {stable.map((block, index) => (
          <MarkdownBlock key={index} source={block} components={components} />
        ))}
        {tail ? <MarkdownBlock source={tail} components={components} /> : null}
      </div>
    </NoteBoundary>
  );
});
