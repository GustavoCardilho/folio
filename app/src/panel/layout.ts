/**
 * Pure layout and state-transition rules for the side panel columns
 * (`page | document | chat`). Kept free of React so every edge case can be
 * tested directly with `bun test`.
 */

export type PanelDocument =
  | { kind: "note"; path: string }
  | { kind: "pdf"; path: string; page?: number };

export type PanelKind = "document" | "chat";

/** Minimum width kept for the main page column (design section 1). */
export const MIN_PAGE_WIDTH = 420;

/** Minimum usable widths for the side columns. */
export const MIN_DOCUMENT_WIDTH = 320;
export const MIN_CHAT_WIDTH = 300;

export const MIN_PANEL_PERCENT = 15;
export const MAX_PANEL_PERCENT = 65;

export interface PanelSizes {
  /** Preferred percentage width of the document column (15..65). */
  document: number;
  /** Preferred percentage width of the chat column (15..65). */
  chat: number;
}

export const DEFAULT_PANEL_SIZES: PanelSizes = {
  document: 42,
  chat: 30,
};

export interface PanelOpenState {
  document: PanelDocument | null;
  chatOpen: boolean;
  lastOpened: PanelKind | null;
}

export interface PanelColumnSpec {
  defaultSize: number;
  minSize: number;
  maxSize: number;
}

export interface ComputedPanelLayout {
  page: PanelColumnSpec;
  document?: PanelColumnSpec;
  chat?: PanelColumnSpec;
}

function clamp(value: number, min: number, max: number): number {
  return Math.max(min, Math.min(max, value));
}

function roundPercent(value: number): number {
  return Math.round(value * 100) / 100;
}

function sanitizeOne(value: unknown, fallback: number): number {
  if (typeof value !== "number" || !Number.isFinite(value)) return fallback;
  return roundPercent(clamp(value, MIN_PANEL_PERCENT, MAX_PANEL_PERCENT));
}

/** Clamp and repair persisted panel widths from localStorage. */
export function sanitizePanelSizes(raw: Partial<PanelSizes> | undefined): PanelSizes {
  return {
    document: sanitizeOne(raw?.document, DEFAULT_PANEL_SIZES.document),
    chat: sanitizeOne(raw?.chat, DEFAULT_PANEL_SIZES.chat),
  };
}

/** Whether page, document and chat all fit side by side. */
export function canCoexist(contentWidth: number): boolean {
  if (!Number.isFinite(contentWidth) || contentWidth <= 0) return false;
  return contentWidth >= MIN_PAGE_WIDTH + MIN_DOCUMENT_WIDTH + MIN_CHAT_WIDTH;
}

/** Below this, document and chat no longer fit next to each other either. */
export const MIN_PAIR_WIDTH = 760;

/** Sidebar widths and breakpoint of `components/ui/sidebar.tsx`, in pixels. */
export const SIDEBAR_WIDTH = 256;
export const SIDEBAR_ICON_WIDTH = 48;
export const SIDEBAR_SHEET_BELOW = 768;

/**
 * - `columns`: everything that is open sits side by side.
 * - `cover`: the document takes the page's place, next to the chat.
 * - `single`: only the side column opened last shows; the other waits behind it.
 */
export type WorkspaceMode = "columns" | "cover" | "single";

export interface SidebarChoice {
  /** What the user wants. */
  open: boolean;
  /** Changed by the user while Folio had it collapsed: leave it alone. */
  pinned: boolean;
}

export interface Workspace {
  mode: WorkspaceMode;
  sidebarOpen: boolean;
  /** Width right of the sidebar, once it settles. */
  contentWidth: number;
}

/**
 * Make room for document and chat together: first the sidebar shrinks to its
 * icons, then the document covers the page, and only then one hides the other.
 */
export function resolveWorkspace(
  windowWidth: number,
  sidebar: SidebarChoice,
  hasDocument: boolean,
  hasChat: boolean,
): Workspace {
  const widthWith = (open: boolean) =>
    windowWidth < SIDEBAR_SHEET_BELOW
      ? windowWidth
      : windowWidth - (open ? SIDEBAR_WIDTH : SIDEBAR_ICON_WIDTH);
  const wanted: Workspace = {
    mode: "columns",
    sidebarOpen: sidebar.open,
    contentWidth: widthWith(sidebar.open),
  };
  if (!hasDocument || !hasChat || canCoexist(wanted.contentWidth)) return wanted;

  const sidebarOpen = sidebar.open && sidebar.pinned;
  const contentWidth = widthWith(sidebarOpen);
  if (canCoexist(contentWidth)) return { mode: "columns", sidebarOpen, contentWidth };
  if (contentWidth >= MIN_PAIR_WIDTH) return { mode: "cover", sidebarOpen, contentWidth };
  return { ...wanted, mode: "single" };
}

/** The user toggled the sidebar. */
export function resolveSidebarToggle(open: boolean, bothOpen: boolean): SidebarChoice {
  return { open, pinned: bothOpen };
}

export function resolveOpenDocument(state: PanelOpenState, doc: PanelDocument): PanelOpenState {
  return { ...state, document: doc, lastOpened: "document" };
}

export function resolveCloseDocument(state: PanelOpenState): PanelOpenState {
  if (state.document === null) return state;
  return { document: null, chatOpen: state.chatOpen, lastOpened: state.chatOpen ? "chat" : null };
}

export function resolveSetChatOpen(state: PanelOpenState, open: boolean): PanelOpenState {
  if (open) return { ...state, chatOpen: true, lastOpened: "chat" };
  return { ...state, chatOpen: false, lastOpened: state.document ? "document" : null };
}

/** What is on screen: in `single` mode the column opened last hides the other. */
export function visiblePanels(
  state: PanelOpenState,
  mode: WorkspaceMode,
): { document: PanelDocument | null; chatOpen: boolean } {
  if (mode !== "single") return { document: state.document, chatOpen: state.chatOpen };
  return state.lastOpened === "chat"
    ? { document: null, chatOpen: state.chatOpen }
    : { document: state.document, chatOpen: false };
}

/**
 * Compute valid percentage sizes and min/max constraints for `ResizablePanelGroup`.
 * Guarantees `sum(defaultSize) === 100` and `sum(minSize) <= 100` for every width.
 */
export function computePanelLayout(
  containerWidth: number,
  hasDocument: boolean,
  hasChat: boolean,
  saved: PanelSizes,
  mode: WorkspaceMode = "columns",
): ComputedPanelLayout {
  if (!hasDocument && !hasChat) {
    return {
      page: { defaultSize: 100, minSize: 100, maxSize: 100 },
    };
  }

  const width = Number.isFinite(containerWidth) && containerWidth > 0 ? containerWidth : 1024;
  const sizes = sanitizePanelSizes(saved);

  // The page keeps its place in the group, without width, so it never unmounts.
  if (mode === "cover" && hasDocument && hasChat) {
    const minChat = roundPercent((MIN_CHAT_WIDTH / width) * 100);
    const minDoc = roundPercent((MIN_DOCUMENT_WIDTH / width) * 100);
    const chat = roundPercent(clamp(sizes.chat, minChat, 100 - minDoc));
    return {
      page: { defaultSize: 0, minSize: 0, maxSize: 0 },
      document: {
        defaultSize: roundPercent(100 - chat),
        minSize: minDoc,
        maxSize: roundPercent(100 - minChat),
      },
      chat: { defaultSize: chat, minSize: minChat, maxSize: roundPercent(100 - minDoc) },
    };
  }

  // Compute minimum percentages from pixel minimums, scaling down proportionally
  // if the container itself is narrower than the sum of minimums.
  let minPagePct = (MIN_PAGE_WIDTH / width) * 100;
  let minDocPct = hasDocument ? (MIN_DOCUMENT_WIDTH / width) * 100 : 0;
  let minChatPct = hasChat ? (MIN_CHAT_WIDTH / width) * 100 : 0;

  const minSum = minPagePct + minDocPct + minChatPct;
  if (minSum > 100) {
    const scale = 96 / minSum;
    minPagePct *= scale;
    minDocPct *= scale;
    minChatPct *= scale;
  }

  minPagePct = roundPercent(minPagePct);
  minDocPct = roundPercent(minDocPct);
  minChatPct = roundPercent(minChatPct);

  const availableForSides = Math.max(0, 100 - minPagePct);

  if (hasDocument && !hasChat) {
    const docMax = roundPercent(Math.max(minDocPct, Math.min(MAX_PANEL_PERCENT, availableForSides)));
    const docSize = roundPercent(clamp(sizes.document, minDocPct, docMax));
    const pageSize = roundPercent(100 - docSize);
    return {
      page: { defaultSize: pageSize, minSize: minPagePct, maxSize: roundPercent(100 - minDocPct) },
      document: { defaultSize: docSize, minSize: minDocPct, maxSize: docMax },
    };
  }

  if (!hasDocument && hasChat) {
    const chatMax = roundPercent(Math.max(minChatPct, Math.min(MAX_PANEL_PERCENT, availableForSides)));
    const chatSize = roundPercent(clamp(sizes.chat, minChatPct, chatMax));
    const pageSize = roundPercent(100 - chatSize);
    return {
      page: { defaultSize: pageSize, minSize: minPagePct, maxSize: roundPercent(100 - minChatPct) },
      chat: { defaultSize: chatSize, minSize: minChatPct, maxSize: chatMax },
    };
  }

  // Both document and chat are open.
  let docSize = Math.max(minDocPct, Math.min(MAX_PANEL_PERCENT, sizes.document));
  let chatSize = Math.max(minChatPct, Math.min(MAX_PANEL_PERCENT, sizes.chat));
  const sidesRequested = docSize + chatSize;
  if (sidesRequested > availableForSides) {
    const minSides = minDocPct + minChatPct;
    const extraAvailable = Math.max(0, availableForSides - minSides);
    const extraRequested = Math.max(0, sidesRequested - minSides);
    if (extraRequested > 0 && extraAvailable > 0) {
      const ratio = extraAvailable / extraRequested;
      docSize = minDocPct + (docSize - minDocPct) * ratio;
      chatSize = minChatPct + (chatSize - minChatPct) * ratio;
    } else {
      docSize = minDocPct;
      chatSize = minChatPct;
    }
  }

  docSize = roundPercent(docSize);
  chatSize = roundPercent(chatSize);
  const pageSize = roundPercent(100 - docSize - chatSize);

  return {
    page: {
      defaultSize: pageSize,
      minSize: minPagePct,
      maxSize: roundPercent(100 - minDocPct - minChatPct),
    },
    document: {
      defaultSize: docSize,
      minSize: minDocPct,
      maxSize: roundPercent(Math.max(minDocPct, Math.min(MAX_PANEL_PERCENT, 100 - minPagePct - minChatPct))),
    },
    chat: {
      defaultSize: chatSize,
      minSize: minChatPct,
      maxSize: roundPercent(Math.max(minChatPct, Math.min(MAX_PANEL_PERCENT, 100 - minPagePct - minDocPct))),
    },
  };
}

/** Merge resized layout percentages into the persisted `PanelSizes`. */
export function extractUpdatedSizes(
  current: PanelSizes,
  layout: Record<string, number>,
  hasDocument: boolean,
  hasChat: boolean,
): PanelSizes {
  const nextDoc =
    hasDocument && typeof layout.document === "number" && Number.isFinite(layout.document)
      ? sanitizeOne(layout.document, current.document)
      : current.document;
  const nextChat =
    hasChat && typeof layout.chat === "number" && Number.isFinite(layout.chat)
      ? sanitizeOne(layout.chat, current.chat)
      : current.chat;
  return { document: nextDoc, chat: nextChat };
}

const DEFAULT_MAX_HISTORY = 50;

export function pushPanelNoteHistory(
  history: readonly string[],
  path: string,
  max: number = DEFAULT_MAX_HISTORY,
): string[] {
  if (history.at(-1) === path) return [...history];
  return [...history, path].slice(-max);
}

export function popPanelNoteHistory(history: readonly string[]): string[] {
  if (history.length <= 1) return [...history];
  return history.slice(0, -1);
}
