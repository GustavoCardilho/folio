/**
 * Writes the static brand SVGs and Windows setup wizard bitmaps from the
 * mark's geometry (`mark.ts`), so the files never drift from the component.
 * Run from `app/`:
 *
 *   bun src/brand/generate-assets.ts
 *   rsvg-convert -w 1024 -h 1024 src/brand/app-icon.svg -o /tmp/folio-icon.png
 *   bun x tauri icon /tmp/folio-icon.png
 *
 * then keep only the icon files `src-tauri/tauri.conf.json` lists (see
 * docs/brand.md, "App icons"). Requires `rsvg-convert` on PATH for the
 * Windows wizard BMPs.
 */
import { spawnSync } from "node:child_process";
import { mkdirSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { inflateSync } from "node:zlib";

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

/** Light-theme palette tokens from `app/src/index.css` / `docs/brand.md`. */
const BRAND_UI = {
  sidebar: "#f7f5f1",
  border: "#e8e4dd",
  ink: "#2f2b25",
  white: "#ffffff",
} as const;

/**
 * Lowercase `folio` wordmark outlines from `@fontsource-variable/fraunces`
 * (`wght=600`, tight tracking `-0.025em`) normalized to a 204.74 × 75.58 box.
 * The `i` is dotless (`ı`) so its dot can be drawn separately in coral,
 * matching `Logo.tsx`.
 */
const WORDMARK = {
  width: 204.74,
  height: 75.58,
  path:
    "M21.8 66.3Q21.8 67.7 22.3 68.6Q22.9 69.4 24.1 69.5L29.2 70.1Q30.4 70.2 30.9 70.8Q31.5 71.4 31.5 72.2Q31.5 74.3 28.8 74.3H3.4Q2.2 74.3 1.5 73.8Q0.8 73.3 0.8 72.3Q0.8 71.5 1.3 70.9Q1.8 70.4 3 70.1L5.1 69.6Q6.5 69.2 7.1 68.4Q7.7 67.7 7.7 66.4V36.6Q7.7 35.6 7.2 35Q6.7 34.3 5.3 33.8L2.8 33Q1.2 32.3 0.6 31.7Q0 31.1 0 30.4Q0 29.5 0.6 29Q1.2 28.5 2.5 28.5H10.8L7.8 30.2V28.6Q7.8 27.2 7 25.8Q6.2 24.5 5.1 23Q4 21.5 3.2 19.6Q2.5 17.7 2.5 15.1Q2.5 9 6.9 5.2Q11.4 1.5 19.3 1.5Q24.4 1.5 27.9 3.1Q31.4 4.7 33.3 7.4Q35.1 10 35.1 13.2Q35.1 16.3 33.4 18Q31.7 19.7 29 19.7Q26.1 19.7 24.3 17.9Q22.5 16.1 22.5 13V10Q22.5 7.6 21.2 6.4Q19.9 5.2 17.7 5.2Q14.9 5.2 13.5 6.9Q12 8.6 12 11.7Q12 14 12.9 15.8Q13.8 17.7 15.1 19.3Q16.4 20.8 17.7 22.2Q19 23.7 19.9 25.2Q20.7 26.7 20.7 28.4V30.7L19.1 28.5H30.8Q32 28.5 32.7 29Q33.3 29.4 33.3 30.3Q33.3 31.7 32 32.5Q30.8 33.4 27.8 33.4H21.8ZM63 25.8Q70.8 25.8 76.6 29Q82.4 32.2 85.7 37.8Q89 43.4 89 50.8Q89 57.9 85.6 63.5Q82.3 69.1 76.3 72.3Q70.4 75.6 62.5 75.6Q54.8 75.6 49 72.4Q43.1 69.2 39.8 63.6Q36.5 57.9 36.5 50.6Q36.5 43.4 39.9 37.9Q43.3 32.3 49.2 29.1Q55.2 25.8 63 25.8ZM66.6 70.4Q70 69.8 72.1 67.2Q74.2 64.6 74.7 60Q75.3 55.4 74.1 48.9Q72.9 42.5 70.7 38.4Q68.5 34.2 65.5 32.3Q62.5 30.5 59 31.1Q55.6 31.6 53.5 34.2Q51.4 36.8 50.9 41.4Q50.3 46 51.5 52.5Q52.7 58.8 54.9 63Q57.1 67.2 60.1 69.1Q63.1 70.9 66.6 70.4ZM113.7 3.2V66.3Q113.7 67.9 114.1 68.6Q114.6 69.3 115.5 69.6L117.4 70.1Q118.3 70.4 118.8 71Q119.2 71.5 119.2 72.2Q119.2 73.2 118.6 73.8Q117.9 74.3 116.5 74.3H96.8Q95.4 74.3 94.7 73.8Q94 73.2 94 72.2Q94 71.5 94.5 71Q94.9 70.4 95.9 70.2L97.9 69.6Q98.8 69.3 99.2 68.6Q99.7 67.9 99.7 66.4V11.6Q99.7 10.3 99.3 9.8Q98.9 9.2 98 9.1L95.4 8.9Q94.4 8.6 94.1 8.2Q93.7 7.8 93.7 7Q93.7 6.2 94.2 5.7Q94.6 5.2 96 4.7L105.3 1.3Q107.2 0.6 108.4 0.3Q109.6 0 110.4 0Q112 0 112.9 0.9Q113.7 1.8 113.7 3.2ZM143 28.6V66.3Q143 67.8 143.4 68.6Q143.9 69.3 144.8 69.6L146.6 70.1Q147.5 70.4 148 71Q148.4 71.5 148.4 72.3Q148.4 73.3 147.7 73.8Q147 74.3 145.7 74.3H126.2Q125 74.3 124.3 73.8Q123.6 73.3 123.6 72.3Q123.6 71.5 124.1 71Q124.5 70.4 125.3 70.2L127.3 69.6Q128.2 69.3 128.6 68.6Q129.1 67.9 129.1 66.4V37.5Q129.1 36.2 128.7 35.7Q128.3 35.1 127.4 34.9L124.8 34.8Q124 34.5 123.5 34.1Q123.1 33.7 123.1 33Q123.1 32.2 123.6 31.7Q124.2 31.1 125.4 30.7L136 27.1Q137.6 26.6 138.6 26.4Q139.5 26.1 140.6 26.1Q141.7 26.1 142.3 26.8Q143 27.4 143 28.6ZM178.8 25.8Q186.5 25.8 192.4 29Q198.2 32.2 201.5 37.8Q204.7 43.4 204.7 50.8Q204.7 57.9 201.4 63.5Q198 69.1 192.1 72.3Q186.1 75.6 178.3 75.6Q170.6 75.6 164.7 72.4Q158.9 69.2 155.6 63.6Q152.3 57.9 152.3 50.6Q152.3 43.4 155.7 37.9Q159.1 32.3 165 29.1Q170.9 25.8 178.8 25.8ZM182.3 70.4Q185.7 69.8 187.8 67.2Q189.9 64.6 190.5 60Q191 55.4 189.8 48.9Q188.7 42.5 186.5 38.4Q184.3 34.2 181.3 32.3Q178.3 30.5 174.7 31.1Q171.3 31.6 169.2 34.2Q167.2 36.8 166.6 41.4Q166.1 46 167.3 52.5Q168.4 58.8 170.6 63Q172.8 67.2 175.8 69.1Q178.8 70.9 182.3 70.4Z",
  dot: { cx: 136, cy: 10.98, r: 9.5 },
} as const;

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

/**
 * Inno Setup modern wizard sidebar (`WizardImageFile`, 164:314 aspect ratio).
 * Rendered at 492×942 (3× the base 164×314 ratio, ~225% modern DPI) on Folio's
 * warm sidebar paper so it sits calmly beside the white wizard page.
 */
function wizardSidebar(width: number, height: number) {
  const markSize = 160;
  const markScale = markSize / TILE.size;
  const markX = (width - markSize) / 2;
  const markY = 264;
  const wordScale = 1;
  const wordX = (width - WORDMARK.width * wordScale) / 2;
  const wordY = markY + markSize + 44;

  return `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 ${width} ${height}" width="${width}" height="${height}">
  <rect width="${width}" height="${height}" fill="${BRAND_UI.sidebar}"/>
  <rect x="${width - 2}" width="2" height="${height}" fill="${BRAND_UI.border}"/>
  <g transform="translate(${markX} ${markY}) scale(${markScale})">
    <rect width="${TILE.size}" height="${TILE.size}" rx="${TILE.radius}" fill="${COLORS.coral}"/>
    ${sheet(COLORS.coral)}
  </g>
  <g transform="translate(${wordX.toFixed(2)} ${wordY}) scale(${wordScale})">
    <path d="${WORDMARK.path}" fill="${BRAND_UI.ink}"/>
    <circle cx="${WORDMARK.dot.cx}" cy="${WORDMARK.dot.cy}" r="${WORDMARK.dot.r}" fill="${COLORS.coral}"/>
  </g>
</svg>
`;
}

/**
 * Inno Setup modern wizard header image (`WizardSmallImageFile`, 1:1 square).
 * Rendered at 160×160 (~250% modern DPI) on pure white so it blends into the
 * white wizard header without a visible seam.
 */
function wizardSmall(size: number) {
  const markSize = 128;
  const markScale = markSize / TILE.size;
  const offset = (size - markSize) / 2;

  return `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 ${size} ${size}" width="${size}" height="${size}">
  <rect width="${size}" height="${size}" fill="${BRAND_UI.white}"/>
  <g transform="translate(${offset} ${offset}) scale(${markScale})">
    <rect width="${TILE.size}" height="${TILE.size}" rx="${TILE.radius}" fill="${COLORS.coral}"/>
    ${sheet(COLORS.coral)}
  </g>
</svg>
`;
}

function paeth(a: number, b: number, c: number): number {
  const p = a + b - c;
  const pa = Math.abs(p - a);
  const pb = Math.abs(p - b);
  const pc = Math.abs(p - c);
  if (pa <= pb && pa <= pc) return a;
  if (pb <= pc) return b;
  return c;
}

/** Decodes an 8-bit non-interlaced RGB/RGBA PNG and writes a 24-bit BI_RGB BMP. */
function pngToBmp24(png: Buffer): Buffer {
  const sig = Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]);
  if (png.length < 8 || !png.subarray(0, 8).equals(sig)) {
    throw new Error("Expected PNG output from rsvg-convert");
  }

  let width = 0;
  let height = 0;
  let bitDepth = 0;
  let colorType = 0;
  let interlace = 0;
  const idat: Buffer[] = [];

  let pos = 8;
  while (pos + 8 <= png.length) {
    const length = png.readUInt32BE(pos);
    const type = png.toString("ascii", pos + 4, pos + 8);
    const data = png.subarray(pos + 8, pos + 8 + length);
    pos += 12 + length;

    if (type === "IHDR") {
      width = data.readUInt32BE(0);
      height = data.readUInt32BE(4);
      bitDepth = data[8]!;
      colorType = data[9]!;
      interlace = data[12]!;
    } else if (type === "IDAT") {
      idat.push(data);
    } else if (type === "IEND") {
      break;
    }
  }

  if (bitDepth !== 8 || (colorType !== 2 && colorType !== 6) || interlace !== 0) {
    throw new Error(
      `Unsupported PNG format (bitDepth=${bitDepth}, colorType=${colorType}, interlace=${interlace})`,
    );
  }

  const bpp = colorType === 6 ? 4 : 3;
  const rowBytes = width * bpp;
  const raw = inflateSync(Buffer.concat(idat));
  const recon = Buffer.alloc(rowBytes * height);

  for (let y = 0; y < height; y++) {
    const srcOff = y * (1 + rowBytes);
    const dstOff = y * rowBytes;
    const filter = raw[srcOff]!;

    for (let i = 0; i < rowBytes; i++) {
      const x = raw[srcOff + 1 + i]!;
      const left = i >= bpp ? recon[dstOff + i - bpp]! : 0;
      const up = y > 0 ? recon[dstOff - rowBytes + i]! : 0;
      const upLeft = y > 0 && i >= bpp ? recon[dstOff - rowBytes + i - bpp]! : 0;

      let v = x;
      if (filter === 1) v = (x + left) & 0xff;
      else if (filter === 2) v = (x + up) & 0xff;
      else if (filter === 3) v = (x + ((left + up) >> 1)) & 0xff;
      else if (filter === 4) v = (x + paeth(left, up, upLeft)) & 0xff;
      else if (filter !== 0) throw new Error(`Unknown PNG filter ${filter}`);

      recon[dstOff + i] = v;
    }
  }

  const headerSize = 54;
  const rowStride = (width * 3 + 3) & ~3;
  const pixelBytes = rowStride * height;
  const bmp = Buffer.alloc(headerSize + pixelBytes);

  bmp.write("BM", 0, "ascii");
  bmp.writeUInt32LE(bmp.length, 2);
  bmp.writeUInt32LE(headerSize, 10);
  bmp.writeUInt32LE(40, 14);
  bmp.writeInt32LE(width, 18);
  bmp.writeInt32LE(height, 22);
  bmp.writeUInt16LE(1, 26);
  bmp.writeUInt16LE(24, 28);
  bmp.writeUInt32LE(0, 30);
  bmp.writeUInt32LE(pixelBytes, 34);
  bmp.writeInt32LE(3780, 38);
  bmp.writeInt32LE(3780, 42);

  for (let y = 0; y < height; y++) {
    const srcRow = (height - 1 - y) * rowBytes;
    const dstRow = headerSize + y * rowStride;
    for (let x = 0; x < width; x++) {
      const s = srcRow + x * bpp;
      let r = recon[s]!;
      let g = recon[s + 1]!;
      let b = recon[s + 2]!;
      if (bpp === 4) {
        const a = recon[s + 3]!;
        if (a < 255) {
          r = Math.round((r * a + 255 * (255 - a)) / 255);
          g = Math.round((g * a + 255 * (255 - a)) / 255);
          b = Math.round((b * a + 255 * (255 - a)) / 255);
        }
      }
      const d = dstRow + x * 3;
      bmp[d] = b;
      bmp[d + 1] = g;
      bmp[d + 2] = r;
    }
  }

  return bmp;
}

function renderBmp24(svg: string, width: number, height: number): Buffer {
  const res = spawnSync("rsvg-convert", ["-w", String(width), "-h", String(height), "-f", "png"], {
    input: svg,
    maxBuffer: width * height * 4 + 1024 * 1024,
  });
  if (res.error) {
    throw new Error(`Failed to run rsvg-convert: ${res.error.message}`);
  }
  if (res.status !== 0) {
    throw new Error(`rsvg-convert exited ${res.status}: ${res.stderr.toString("utf8")}`);
  }
  return pngToBmp24(res.stdout);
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

const bitmaps: Array<{ path: string; width: number; height: number; svg: string }> = [
  {
    path: join(repo, "packaging/windows/assets/wizard.bmp"),
    width: 492,
    height: 942,
    svg: wizardSidebar(492, 942),
  },
  {
    path: join(repo, "packaging/windows/assets/wizard-small.bmp"),
    width: 160,
    height: 160,
    svg: wizardSmall(160),
  },
];

for (const { path, width, height, svg } of bitmaps) {
  mkdirSync(dirname(path), { recursive: true });
  writeFileSync(path, renderBmp24(svg, width, height));
  console.log("wrote", path, `(${width}x${height} 24-bit BMP)`);
}
