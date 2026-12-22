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

/**
 * Whether both the document and chat columns can stay open at once without
 * pushing the main page column below `MIN_PAGE_WIDTH` (420px).
 */
export function canCoexist(containerWidth: number): boolean {
  if (!Number.isFinite(containerWidth) || containerWidth <= 0) return false;
  return containerWidth >= MIN_PAGE_WIDTH + MIN_DOCUMENT_WIDTH + MIN_CHAT_WIDTH;
}

export function resolveOpenDocument(
  state: PanelOpenState,
  doc: PanelDocument,
  containerWidth: number,
): PanelOpenState {
  const keepChat = state.chatOpen && canCoexist(containerWidth);
  return {
    document: doc,
    chatOpen: keepChat,
    lastOpened: "document",
  };
}

export function resolveSetChatOpen(
  state: PanelOpenState,
  open: boolean,
  containerWidth: number,
): PanelOpenState {
  if (!open) {
    return {
      document: state.document,
      chatOpen: false,
      lastOpened: state.document ? "document" : null,
    };
  }
  const keepDocument = state.document !== null && canCoexist(containerWidth);
  return {
    document: keepDocument ? state.document : null,
    chatOpen: true,
    lastOpened: "chat",
  };
}

/**
 * If the window shrinks while both side columns are open so the page can no
 * longer keep 420px, drop the older column and keep the most recently opened.
 */
export function resolveWidthShrink(
  state: PanelOpenState,
  containerWidth: number,
): PanelOpenState {
  if (!state.document || !state.chatOpen || canCoexist(containerWidth)) return state;
  if (state.lastOpened === "chat") {
    return { document: null, chatOpen: true, lastOpened: "chat" };
  }
  return { document: state.document, chatOpen: false, lastOpened: "document" };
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
): ComputedPanelLayout {
  if (!hasDocument && !hasChat) {
    return {
      page: { defaultSize: 100, minSize: 100, maxSize: 100 },
    };
  }

  const width = Number.isFinite(containerWidth) && containerWidth > 0 ? containerWidth : 1024;
  const sizes = sanitizePanelSizes(saved);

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
