import {
  useCallback,
  useEffect,
  useMemo,
  useRef,
  useState,
  type KeyboardEvent,
  type ReactNode,
} from "react";
import type { GroupImperativeHandle, Layout, LayoutChangedMeta } from "react-resizable-panels";

import { ResizableHandle, ResizablePanel, ResizablePanelGroup } from "@/components/ui/resizable";
import { useAskFolio, useChatActions } from "@/folio/chat";
import { usePreferences } from "@/settings/preferences";
import { NoteView } from "@/tools/markdown-reader/NoteView";
import { useReader } from "@/tools/markdown-reader/reader";
import { PdfViewer } from "@/tools/pdf-reader/PdfViewer";
import { usePdfReader } from "@/tools/pdf-reader/reader";
import { ChatPanel } from "./ChatPanel";
import {
  computePanelLayout,
  extractUpdatedSizes,
  popPanelNoteHistory,
  pushPanelNoteHistory,
} from "./layout";
import { usePanel, usePanelHost } from "./panel";

/**
 * Renders a note inside the document side column with its own navigation
 * history (following links between notes stays inside the panel) and a button
 * to promote it to the full-page reader.
 */
function NotePanel({ path, onClose }: { path: string; onClose: () => void }) {
  const { openNote } = useReader();
  const askFolioWithFile = useAskFolio();
  const [history, setHistory] = useState<string[]>([path]);

  // Opening a new note from outside resets the panel's history stack.
  useEffect(() => {
    setHistory([path]);
  }, [path]);

  const currentPath = history.at(-1) ?? path;

  const navigate = useCallback((nextPath: string) => {
    setHistory((prev) => pushPanelNoteHistory(prev, nextPath));
  }, []);

  const pop = useCallback(() => {
    setHistory((prev) => popPanelNoteHistory(prev));
  }, []);

  const goBack = history.length > 1 ? pop : null;

  const expandFullScreen = useCallback(() => {
    openNote(currentPath);
    onClose();
  }, [currentPath, onClose, openNote]);

  const askFolio = useCallback(() => {
    askFolioWithFile(currentPath);
  }, [askFolioWithFile, currentPath]);

  return (
    <NoteView
      path={currentPath}
      variant="panel"
      onNavigate={navigate}
      goBack={goBack}
      onAskFolio={askFolio}
      onExpandFullScreen={expandFullScreen}
      onClose={onClose}
    />
  );
}

function PdfDocumentPanel({
  path,
  page,
  onClose,
}: {
  path: string;
  page?: number;
  onClose: () => void;
}) {
  const { openPdfInReader } = usePdfReader();
  const { reportVisiblePage } = useChatActions();
  const askFolioWithFile = useAskFolio();

  const expandFullScreen = useCallback(
    (currentPage: number) => {
      openPdfInReader(path, currentPage);
      onClose();
    },
    [onClose, openPdfInReader, path],
  );

  const askFolio = useCallback(() => {
    askFolioWithFile(path);
  }, [askFolioWithFile, path]);

  return (
    <PdfViewer
      path={path}
      initialPage={page}
      variant="panel"
      onAskFolio={askFolio}
      onPageChange={reportVisiblePage}
      onExpandFullScreen={expandFullScreen}
      onClose={onClose}
    />
  );
}

/**
 * Horizontal resizable split inside `SidebarInset`: `page | document | chat`.
 * Sizes persist in preferences; Esc inside a side column closes that column.
 */
export function SidePanel({ children }: { children: ReactNode }) {
  const { document, chatOpen, closeDocument, setChatOpen } = usePanel();
  const { containerWidth, setContainerWidth } = usePanelHost();
  const { preferences, setPreference } = usePreferences();

  const hostRef = useRef<HTMLDivElement>(null);
  const groupRef = useRef<GroupImperativeHandle>(null);

  const hasDocument = document !== null;
  const hasChat = chatOpen;

  // Measure the real SidebarInset width so layout rules account for sidebar state.
  useEffect(() => {
    const el = hostRef.current;
    if (!el) return;
    setContainerWidth(el.clientWidth);
    const observer = new ResizeObserver((entries) => {
      const width = entries[0]?.contentRect.width ?? el.clientWidth;
      setContainerWidth(width);
    });
    observer.observe(el);
    return () => observer.disconnect();
  }, [setContainerWidth]);

  const layout = useMemo(
    () => computePanelLayout(containerWidth, hasDocument, hasChat, preferences.panelSizes),
    [containerWidth, hasDocument, hasChat, preferences.panelSizes],
  );

  // Apply persisted sizes once child panels have registered with the Group.
  const latestLayoutRef = useRef(layout);
  latestLayoutRef.current = layout;

  useEffect(() => {
    const group = groupRef.current;
    if (!group) return;
    const current = latestLayoutRef.current;
    const target: Layout = { page: current.page.defaultSize };
    if (hasDocument && current.document) target.document = current.document.defaultSize;
    if (hasChat && current.chat) target.chat = current.chat.defaultSize;
    const registered = group.getLayout();
    const targetIds = Object.keys(target);
    if (
      Object.keys(registered).length === targetIds.length &&
      targetIds.every((id) => id in registered)
    ) {
      group.setLayout(target);
    }
  }, [hasDocument, hasChat]);

  const handleLayoutChanged = useCallback(
    (nextLayout: Layout, meta: LayoutChangedMeta) => {
      if (!meta.isUserInteraction) return;
      const source = meta.requestedLayout ?? nextLayout;
      const updated = extractUpdatedSizes(preferences.panelSizes, source, hasDocument, hasChat);
      if (
        updated.document !== preferences.panelSizes.document ||
        updated.chat !== preferences.panelSizes.chat
      ) {
        setPreference("panelSizes", updated);
      }
    },
    [hasChat, hasDocument, preferences.panelSizes, setPreference],
  );

  const handleDocumentKeyDown = useCallback(
    (event: KeyboardEvent<HTMLElement>) => {
      if (event.key === "Escape" && !event.defaultPrevented) {
        event.stopPropagation();
        closeDocument();
      }
    },
    [closeDocument],
  );

  const handleChatKeyDown = useCallback(
    (event: KeyboardEvent<HTMLElement>) => {
      if (event.key === "Escape" && !event.defaultPrevented) {
        event.stopPropagation();
        setChatOpen(false);
      }
    },
    [setChatOpen],
  );

  return (
    <div ref={hostRef} className="h-full w-full overflow-hidden">
      <ResizablePanelGroup
        id="folio-workspace"
        orientation="horizontal"
        groupRef={groupRef}
        onLayoutChanged={handleLayoutChanged}
        className="h-full w-full"
      >
        <ResizablePanel
          id="page"
          defaultSize={`${layout.page.defaultSize}%`}
          minSize={`${layout.page.minSize}%`}
          maxSize={`${layout.page.maxSize}%`}
          className="min-w-0"
        >
          {children}
        </ResizablePanel>

        {hasDocument && layout.document ? (
          <>
            <ResizableHandle withHandle aria-label="Redimensionar painel do documento" />
            <ResizablePanel
              id="document"
              defaultSize={`${layout.document.defaultSize}%`}
              minSize={`${layout.document.minSize}%`}
              maxSize={`${layout.document.maxSize}%`}
              className="min-w-0"
            >
              <aside
                aria-label="Painel do documento"
                data-testid="document-panel-column"
                onKeyDown={handleDocumentKeyDown}
                className="h-full overflow-hidden bg-background"
              >
                {document.kind === "note" ? (
                  <NotePanel path={document.path} onClose={closeDocument} />
                ) : (
                  <PdfDocumentPanel path={document.path} page={document.page} onClose={closeDocument} />
                )}
              </aside>
            </ResizablePanel>
          </>
        ) : null}

        {hasChat && layout.chat ? (
          <>
            <ResizableHandle withHandle aria-label="Redimensionar painel do chat" />
            <ResizablePanel
              id="chat"
              defaultSize={`${layout.chat.defaultSize}%`}
              minSize={`${layout.chat.minSize}%`}
              maxSize={`${layout.chat.maxSize}%`}
              className="min-w-0"
            >
              <aside
                aria-label="Chat do Folio"
                data-testid="chat-panel-column"
                onKeyDown={handleChatKeyDown}
                className="h-full overflow-hidden bg-background"
              >
                <ChatPanel onClose={() => setChatOpen(false)} />
              </aside>
            </ResizablePanel>
          </>
        ) : null}
      </ResizablePanelGroup>
    </div>
  );
}
