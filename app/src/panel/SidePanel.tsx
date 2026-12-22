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

import { ArrowLeft } from "lucide-react";

import { registerDropZone } from "@/api";
import { useNavigation } from "@/app/navigation";
import { Button } from "@/components/ui/button";
import { ResizableHandle, ResizablePanel, ResizablePanelGroup } from "@/components/ui/resizable";
import { useAskFolio, useChatActions } from "@/folio/chat";
import { documentKindForPath } from "@/folio/chat-logic";
import { useFolio } from "@/folio/folio";
import { cn } from "@/lib/utils";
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
import { usePanel, usePanelHost, type PanelDocument } from "./panel";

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
  const { mode, contentWidth } = usePanelHost();
  const { view, pendingFiles } = useNavigation();
  const { openDocument } = usePanel();
  const { say, playSound } = useFolio();
  const { preferences, setPreference } = usePreferences();

  const documentRef = useRef<HTMLElement>(null);
  const groupRef = useRef<GroupImperativeHandle>(null);

  const hasDocument = document !== null;
  const hasChat = chatOpen;

  const covering = mode === "cover" && hasDocument && hasChat;

  // Going somewhere shows it: a document over the page steps aside, unless it
  // arrived together with the new page.
  const place = `${view}#${pendingFiles?.seq ?? ""}`;
  const lastRef = useRef<{ place: string; document: PanelDocument | null }>({ place, document });
  useEffect(() => {
    const last = lastRef.current;
    lastRef.current = { place, document };
    // `pendingFiles` goes back to empty once the page took them.
    const moved = last.place !== place && !last.place.startsWith(place);
    if (covering && moved && last.document === document) closeDocument();
  }, [closeDocument, covering, document, place]);

  // The page under a document must not take what is dropped on the document.
  useEffect(() => {
    if (!covering) return;
    return registerDropZone({
      contains: (x, y) => {
        const rect = documentRef.current?.getBoundingClientRect();
        return !!rect && x >= rect.left && x <= rect.right && y >= rect.top && y <= rect.bottom;
      },
      onDragStateChange: () => {},
      onDrop: (paths) => {
        const path = paths.find((p) => documentKindForPath(p) !== null);
        if (!path) {
          say({ tone: "info", text: "Aqui eu só abro PDFs e notas em Markdown." });
          return;
        }
        playSound("drop");
        openDocument({ kind: documentKindForPath(path)!, path });
      },
    });
  }, [covering, openDocument, playSound, say]);

  const layout = useMemo(
    () => computePanelLayout(contentWidth, hasDocument, hasChat, preferences.panelSizes, mode),
    [contentWidth, hasDocument, hasChat, mode, preferences.panelSizes],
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
  }, [hasDocument, hasChat, mode, contentWidth]);

  const handleLayoutChanged = useCallback(
    (nextLayout: Layout, meta: LayoutChangedMeta) => {
      if (!meta.isUserInteraction) return;
      const source = meta.requestedLayout ?? nextLayout;
      const updated = extractUpdatedSizes(
        preferences.panelSizes,
        source,
        // Covering the page is not a width the user picked for the document.
        hasDocument && !covering,
        hasChat,
      );
      if (
        updated.document !== preferences.panelSizes.document ||
        updated.chat !== preferences.panelSizes.chat
      ) {
        setPreference("panelSizes", updated);
      }
    },
    [covering, hasChat, hasDocument, preferences.panelSizes, setPreference],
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
    <div className="h-full w-full overflow-hidden">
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
          {/* Hidden, not unmounted: the page keeps what the user was doing. */}
          <div
            inert={covering}
            data-testid="page-column"
            className={cn("h-full", covering && "invisible w-[420px]")}
          >
            {children}
          </div>
        </ResizablePanel>

        {hasDocument && layout.document ? (
          <>
            <ResizableHandle
              withHandle
              disabled={covering}
              className={cn(covering && "hidden")}
              aria-label="Redimensionar painel do documento"
            />
            <ResizablePanel
              id="document"
              defaultSize={`${layout.document.defaultSize}%`}
              minSize={`${layout.document.minSize}%`}
              maxSize={`${layout.document.maxSize}%`}
              className="min-w-0"
            >
              <aside
                ref={documentRef}
                aria-label="Painel do documento"
                data-testid="document-panel-column"
                onKeyDown={handleDocumentKeyDown}
                className="flex h-full flex-col overflow-hidden bg-background"
              >
                {covering ? (
                  <div className="flex shrink-0 items-center border-b border-border/60 px-2 py-1.5">
                    <Button
                      type="button"
                      variant="ghost"
                      size="sm"
                      data-testid="back-to-page"
                      onClick={() => {
                        playSound("click");
                        closeDocument();
                      }}
                    >
                      <ArrowLeft className="size-4" aria-hidden="true" />
                      Voltar para a página
                    </Button>
                  </div>
                ) : null}
                <div className="min-h-0 flex-1">
                  {document.kind === "note" ? (
                    <NotePanel path={document.path} onClose={closeDocument} />
                  ) : (
                    <PdfDocumentPanel path={document.path} page={document.page} onClose={closeDocument} />
                  )}
                </div>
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
