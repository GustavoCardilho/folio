import type { FolioMessage, FolioTone } from "./folio";

/**
 * Pure rules behind the Folio feed: how messages group into a conversation,
 * how long each one stays, and which face the mascot makes. Kept free of
 * React so they can be tested with `bun test`.
 */

/** How long Folio "types" before a bubble shows up. */
export const TYPING_MS = 400;

/** Bubbles shown at once; older ones are counted, not drawn. */
export const MAX_VISIBLE = 4;

/** Messages closer than this to the previous one join its group. */
export const GROUP_GAP_MS = 30_000;

const AUTO_DISMISS_MS: Record<FolioTone, number | null> = {
  info: 6_000,
  success: 8_000,
  celebrate: 8_000,
  warning: 12_000,
  error: null,
};

/**
 * Milliseconds before a message leaves on its own, or `null` when it stays
 * until dismissed: errors always stay, and so does anything that offers an
 * action, since the user may still want to click it.
 */
export function autoDismissDelay(message: Pick<FolioMessage, "tone" | "actions">): number | null {
  if (message.actions && message.actions.length > 0) return null;
  return AUTO_DISMISS_MS[message.tone];
}

export interface FeedGroup<T> {
  /** Stable key: the id of the group's first item. */
  key: string;
  items: T[];
}

/**
 * Split items (oldest first) into runs where each item came at most `gapMs`
 * after the previous one, like consecutive chat messages from one sender.
 */
export function groupMessages<T extends { id: string; createdAt: number }>(
  items: T[],
  gapMs: number = GROUP_GAP_MS,
): FeedGroup<T>[] {
  const groups: FeedGroup<T>[] = [];
  let last: T | undefined;
  for (const item of items) {
    const current = groups[groups.length - 1];
    if (current && last && item.createdAt - last.createdAt <= gapMs) {
      current.items.push(item);
    } else {
      groups.push({ key: item.id, items: [item] });
    }
    last = item;
  }
  return groups;
}

export type MascotExpression =
  | "resting"
  | "listening"
  | "thinking"
  | "working"
  | "happy"
  | "celebrating"
  | "worried"
  | "talking";

const TONE_EXPRESSION: Record<FolioTone, MascotExpression> = {
  info: "happy",
  success: "happy",
  celebrate: "celebrating",
  warning: "thinking",
  error: "worried",
};

export function expressionForTone(tone: FolioTone): MascotExpression {
  return TONE_EXPRESSION[tone];
}

/** Messages that arrived after the feed was collapsed, given the ids seen then. */
export function unreadMessages(messages: FolioMessage[], seen: ReadonlySet<string>): FolioMessage[] {
  return messages.filter((m) => !seen.has(m.id));
}

/** What is left to say once the user goes to another page. */
export function withoutPageOffers(messages: FolioMessage[]): FolioMessage[] {
  return messages.some((m) => m.pageOffer) ? messages.filter((m) => !m.pageOffer) : messages;
}

export interface Box {
  left: number;
  top: number;
  right: number;
  bottom: number;
}

/**
 * - `open`: the whole stack of bubbles.
 * - `line`: one line beside the mascot.
 * - `badge`: a count on the mascot.
 */
export type FeedPlacement = "open" | "line" | "badge";

/** Air kept between the feed and a page's main action. */
const CLEARANCE_PX = 8;

function touches(a: Box, b: Box): boolean {
  return (
    a.left - CLEARANCE_PX < b.right &&
    b.left < a.right + CLEARANCE_PX &&
    a.top - CLEARANCE_PX < b.bottom &&
    b.top < a.bottom + CLEARANCE_PX
  );
}

/** The most the feed can show without sitting over a page's main action. */
export function placeFeed(stack: Box | null, line: Box, mainActions: readonly Box[]): FeedPlacement {
  if (stack && !mainActions.some((action) => touches(stack, action))) return "open";
  return mainActions.some((action) => touches(line, action)) ? "badge" : "line";
}
