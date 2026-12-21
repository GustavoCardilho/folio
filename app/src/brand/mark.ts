/**
 * Geometry of the Folio mark, on a 32-unit grid. One source for the React
 * components (`Logo.tsx`) and the static SVGs (`folio-mark.svg`, the app
 * icon, the favicon): keep them in step when this changes.
 *
 * The mark is a sheet of paper on a coral tile. Its top-right corner is
 * folded down (the flap shows the peach back of the paper), two text lines
 * and the margin stem draw an "F", and a small spark sits where the corner
 * used to be: the sheet is about to be worked on.
 */

export const MARK_VIEWBOX = "0 0 32 32";

/** The coral tile behind the sheet. */
export const TILE = { size: 32, radius: 9 } as const;

/** The sheet, with its top-right corner cut along the fold. */
export const PAGE_PATH =
  "M11 7H18L23 12V23A2 2 0 0 1 21 25H11A2 2 0 0 1 9 23V9A2 2 0 0 1 11 7Z";

/**
 * The flap. Folded, its free corner lies on the sheet at (18, 12); flat, it
 * covers the cut at (23, 7). Moving that one vertex in a straight line is
 * exactly how a 180° fold around the diagonal looks when seen from the front,
 * so morphing between these two strings reads as the corner turning over.
 * Same commands and value count in both, so the morph never breaks.
 */
export const FLAP_FOLDED = "M18 7L18 12L23 12Z";
export const FLAP_FLAT = "M18 7L23 7L23 12Z";

/** The "F": the margin stem and two text lines of different lengths. */
export const F_STEM = "M13 14V21.5";
export const F_TOP = "M13 14H19.5";
export const F_MIDDLE = "M13 17.75H17";
export const F_STROKE = 2.2;

/** A four-point spark in the corner the fold left free. */
export const SPARK_PATH =
  "M26.5 2.9Q26.9 5.1 29.1 5.5Q26.9 5.9 26.5 8.1Q26.1 5.9 23.9 5.5Q26.1 5.1 26.5 2.9Z";

/**
 * Fixed colors of the drawing. The tile and the "F" follow `--primary` in
 * the app (so they shift with the theme); the paper and the flap stay the
 * same in light and dark, like a real sheet would.
 */
export const COLORS = {
  coral: "#d74a21", // --primary, light: oklch(0.6 0.185 36)
  coralDark: "#f37344", // --primary, dark: oklch(0.7 0.17 40)
  paper: "#fffaf5", // oklch(0.988 0.008 70)
  flap: "#faccb6", // oklch(0.88 0.06 48), the back of the sheet
} as const;
