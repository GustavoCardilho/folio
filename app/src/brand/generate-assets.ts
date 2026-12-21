/**
 * Writes the static brand SVGs from the mark's geometry (`mark.ts`), so the
 * files never drift from the component. Run from `app/`:
 *
 *   bun src/brand/generate-assets.ts
 *   rsvg-convert -w 1024 -h 1024 src/brand/app-icon.svg -o /tmp/folio-icon.png
 *   bun x tauri icon /tmp/folio-icon.png
 *
 * then keep only the icon files `src-tauri/tauri.conf.json` lists (see
 * docs/brand.md, "App icons").
 */
import { mkdirSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";

import {
  COLORS,
  F_MIDDLE,
  F_STEM,
  F_STROKE,
  F_TOP,
  FLAP_FOLDED,
  PAGE_PATH,
  SPARK_PATH,
  TILE,
} from "./mark";

const app = join(import.meta.dir, "..", "..");
const repo = join(app, "..");

/** The drawing on the 32-unit grid, without the tile. */
function sheet(coral: string, { spark = true, stroke = F_STROKE } = {}) {
  return [
    `<path d="${PAGE_PATH}" fill="${COLORS.paper}"/>`,
    `<path d="${FLAP_FOLDED}" fill="${COLORS.flap}"/>`,
    `<path d="${F_STEM}${F_TOP}${F_MIDDLE}" fill="none" stroke="${coral}" stroke-width="${stroke}" stroke-linecap="round"/>`,
    spark ? `<path d="${SPARK_PATH}" fill="${COLORS.paper}" opacity="0.9"/>` : "",
  ].join("");
}

function mark(coral: string, opts?: { spark?: boolean; stroke?: number }) {
  return `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 32 32" width="32" height="32"><title>Folio</title><rect width="${TILE.size}" height="${TILE.size}" rx="${TILE.radius}" fill="${coral}"/>${sheet(coral, opts)}</svg>\n`;
}

/**
 * The favicon: no spark (it would be one blurry pixel at 16px) and a heavier
 * "F", so its lines land on whole pixels at 16 and 32.
 */
function favicon() {
  return mark(COLORS.coral, { spark: false, stroke: 3 });
}

/**
 * Desktop app icon on a 1024 canvas: the tile inset to 824 (100px margin,
 * as macOS and most Linux themes expect, so it sits level with other
 * icons), the desktop's rounder-than-square radius, and a soft shadow under
 * it. The tile carries the mark's drawing scaled from the 32 grid.
 */
function appIcon() {
  const inset = 100;
  const body = 1024 - inset * 2;
  const k = body / TILE.size;
  return `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 1024 1024" width="1024" height="1024">
  <defs>
    <filter id="shadow" x="-10%" y="-10%" width="120%" height="125%">
      <feGaussianBlur in="SourceAlpha" stdDeviation="14"/>
      <feOffset dy="12" result="blur"/>
      <feComponentTransfer><feFuncA type="linear" slope="0.28"/></feComponentTransfer>
      <feMerge><feMergeNode/><feMergeNode in="SourceGraphic"/></feMerge>
    </filter>
  </defs>
  <g filter="url(#shadow)">
    <rect x="${inset}" y="${inset}" width="${body}" height="${body}" rx="${body * 0.225}" fill="${COLORS.coral}"/>
  </g>
  <g transform="translate(${inset} ${inset}) scale(${k})">${sheet(COLORS.coral)}</g>
</svg>
`;
}

const files: Record<string, string> = {
  [join(app, "src/brand/folio-mark.svg")]: mark(COLORS.coral),
  [join(app, "src/brand/folio-mark-dark.svg")]: mark(COLORS.coralDark),
  [join(app, "src/brand/app-icon.svg")]: appIcon(),
  [join(app, "public/favicon.svg")]: favicon(),
  [join(repo, "docs/assets/folio-mark.svg")]: mark(COLORS.coral),
};

for (const [path, svg] of Object.entries(files)) {
  mkdirSync(dirname(path), { recursive: true });
  writeFileSync(path, svg);
  console.log("wrote", path);
}
