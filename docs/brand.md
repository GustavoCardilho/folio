<p>
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="assets/folio-logo-dark.png">
    <img src="assets/folio-logo-light.png" alt="Folio" width="166">
  </picture>
</p>

# Folio brand guide

Folio is a playful Swiss-army knife for PDFs: calm like a good notebook,
warm like a friend who's good with paper. The identity is one coral accent
on warm paper, a serif name, and a voice that talks to you.

## Logo

**The mark** is a sheet of paper on a coral tile. Its top-right corner is
folded down (a *folio* is a leaf of paper), the folded flap shows the peach
back of the sheet, and the text lines on it draw an **F**. A small spark
sits where the corner used to be: something is about to happen to this
page.

**The wordmark** is `folio`, lowercase, in Fraunces semibold with tight
tracking. The dot of the *i* is coral, the one accent in the word. In
running text the product is still written **Folio**, capitalized.

| File | Use |
|---|---|
| `app/src/brand/Logo.tsx` | `LogoMark`, `Wordmark`, `AnimatedLogoMark` in the app |
| `app/src/brand/mark.ts` | The mark's geometry and fixed colors, the one source for everything below |
| `app/src/brand/folio-mark.svg` / `folio-mark-dark.svg` | The mark on its own, coral for light and dark backgrounds |
| `app/src/brand/app-icon.svg` | The 1024 desktop icon (source of `app/src-tauri/icons/`) |
| `app/public/favicon.svg` | Favicon: no spark, heavier F, for 16–32px |
| `docs/assets/folio-logo-light.png` / `-dark.png` | Mark + wordmark lockup for docs and the README |

### Usage

- Lockup: mark on the left, wordmark to its right, gap ≈ a third of the
  mark's size, wordmark cap height ≈ half the mark. Keep clear space of at
  least the tile's corner radius (9/32 of the mark) around it.
- Sizes: the mark works from 16px (favicon variant) to 1024px. Below 20px,
  use the favicon drawing.
- The tile is always coral (`--primary`): it follows the theme in the app.
  The paper and the flap stay the same warm white and peach in both
  themes, like a real sheet.
- Don't recolor the sheet, rotate the mark, outline it, add a shadow (only
  the desktop icon has one), or put it on a busy photo. Don't set the
  wordmark in another font or capitalize it.

### Motion

`AnimatedLogoMark` is the mark alive, used in the sidebar header:

- **On mount**: the tile pops in (`spring.entrance`), then the F writes
  itself line by line (`transition.check`).
- **On hover** (the whole header button, via `<AnimateIcon animateOnHover
  asChild>`): the corner unfolds flat on a lively spring and settles with a
  small bounce, the sheet leans in 6°, the spark twinkles. It folds back on
  leave.
- Reduced motion: no pop, no draw, no fold; the mark just appears.

### App icons

The desktop icon is the tile inset to 824/1024 (100px margin, the macOS and
Linux convention) with a 22.5% corner radius and a soft shadow. To rebuild
every icon after changing the mark, from `app/`:

```sh
bun src/brand/generate-assets.ts
rsvg-convert -w 1024 -h 1024 src/brand/app-icon.svg -o /tmp/folio-icon.png
bun x tauri icon /tmp/folio-icon.png
```

`tauri icon` also writes Android, iOS, Windows Store and `.icns` files; keep
only what `bundle.icon` in `src-tauri/tauri.conf.json` lists (`32x32.png`,
`128x128.png`, `128x128@2x.png`, `icon.ico`, `icon.png`) and delete the rest.
The README lockups are screenshots of the sidebar header at 4× on a
transparent background (light and dark theme).

## Color

Warm paper neutrals and one lively accent. Coral marks brand moments, focus
and the primary action; everything else stays quiet so motion and Folio's
messages carry the personality. Tokens live in `app/src/index.css`.

| Token | Light | Dark | Role |
|---|---|---|---|
| `--primary` | `oklch(0.6 0.185 36)` `#d74a21` | `oklch(0.7 0.17 40)` `#f37344` | Folio coral: the tile, primary buttons, focus ring, links |
| `--primary-foreground` | `oklch(0.99 0.005 60)` `#fefbf8` | `oklch(0.2 0.01 40)` `#1a1513` | Text on coral |
| `--background` | `oklch(0.99 0.004 85)` `#fdfcf9` | `oklch(0.205 0.003 75)` `#181716` | Warm paper / warm ink page |
| `--foreground` | `oklch(0.29 0.012 75)` `#2f2b25` | `oklch(0.92 0.004 85)` `#e6e4e2` | Body text |
| `--sidebar` | `oklch(0.97 0.005 85)` `#f7f5f1` | `oklch(0.225 0.004 75)` `#1d1b1a` | The sidebar's slightly deeper paper |
| `--muted-foreground` | `oklch(0.56 0.01 75)` `#78746e` | `oklch(0.68 0.006 80)` `#9a9894` | Secondary text |
| `--success` | `oklch(0.62 0.14 155)` `#269e5f` | `oklch(0.72 0.14 155)` `#4ebe7d` | Done, saved |
| `--warning` | `oklch(0.75 0.15 75)` `#e49e22` | `oklch(0.8 0.14 80)` `#edb345` | Careful |
| `--destructive` | `oklch(0.58 0.21 27)` `#db2c2b` | `oklch(0.68 0.19 25)` `#f75d59` | Errors, delete |
| Paper (mark only) | `oklch(0.988 0.008 70)` `#fffaf5` | same | The sheet in the mark |
| Flap (mark only) | `oklch(0.88 0.06 48)` `#faccb6` | same | The back of the folded corner |

Contrast: white on light coral is 4.2:1 (fine for buttons, bold and large
text, and UI). For small coral text on paper, prefer `--foreground` with a
coral underline or icon. Dark-theme coral with its dark foreground is 6.4:1.

## Type

- **Fraunces** (`font-heading`, variable, semibold): the wordmark, page
  titles and big moments. Big, with an emoji or icon beside page titles.
- **Inter** (`font-sans`, variable): everything else. `text-sm` for UI,
  `text-base` for reading.
- Sentence case everywhere ("Mesclar PDFs", not "Mesclar PDFs Rápido").

## Voice and tone

Folio talks to you through its messages (`useFolio().say(...)`; never
banners or toasts). It speaks informal Brazilian Portuguese, says *você*,
and sounds like a helpful friend, not a system.

- **Short.** One line, two at most. The detail goes in `detail`, not in the
  sentence.
- **Warm, not cute.** Friendly verbs, no exclamation storms, no "Oops!".
- **Says what happened and what to do next.** Errors never blame you and
  always offer a way out.
- **Light emoji**: at most one, at the end, and only on good news
  (`success`, `celebrate`). Never on errors or warnings.
- **Active and first person** for what Folio does ("Converti…", "Não
  consegui…"); *você* for what you can do.

| Tone | Example |
|---|---|
| `info` | Solte um PDF aqui ou escolha um arquivo. |
| `success` | Pronto! Sua nota está em *Artigos*. ✨ |
| `celebrate` | 10 PDFs convertidos hoje. Que dia! 🎉 |
| `warning` | Esse PDF parece escaneado; o texto pode sair estranho. |
| `error` | Não consegui ler esse arquivo. Quer tentar outro? |

Avoid: "Erro 0x3F ao processar o documento.", "Operação concluída com
sucesso.", "Por favor, aguarde...". Write instead: "Não consegui abrir esse
PDF.", "Pronto!", "Só um instante…".
