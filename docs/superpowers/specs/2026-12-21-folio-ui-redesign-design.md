# Folio UI redesign: a playful PDF toolbox

## Intent

Folio grows from "PDF → Markdown for Obsidian" into a Swiss-army knife for PDFs, for anyone.
Obsidian becomes one integration (a destination), not the center. The interface should feel
relaxed, dynamic and interactive: Notion-like calm surfaces, springy motion, animated icons,
short sounds, and the Folio mascot talking to the user in chat bubbles.

## Goals

- Rebuild the front end in React + Tailwind v4 + shadcn/ui (Radix base), animated with
  Animate UI (`@animate-ui/react`), icons from the Animate UI registry, sounds from soundcn.
- A Notion-like shell: collapsible sidebar listing tools from a registry, Home, Integrations,
  Settings. New tools are a folder in `src/tools/<id>/` plus one registry entry.
- "Folio speaking": one channel (`useFolio().say`) for notices, results and errors, rendered as
  shadcn `Message` + `Bubble` with the mascot avatar, each tone with a sound.
- New logo and identity: warm paper neutrals, one "folio coral" accent, Inter + Fraunces.
- The window opens maximized.
- Merge PDF and Split PDF appear as "em breve" (coming soon) tools; not implemented.

## Non-goals

- No backend change to conversion. `vault` in the shared config stays the output root; any
  folder works. "Abrir no Obsidian" is offered only when the Obsidian integration is on.
- No router: navigation is in-app state (a desktop window has no address bar).
- No new tool implementations.

## Anti-goals

- Losing any current converter behavior (queue, retry, options, open in Obsidian, drag and drop).
- Motion that makes frequent actions wait; sounds that cannot be turned off.

## Approaches considered

1. **React + Tailwind + shadcn with a central tool registry, state-based navigation** (chosen):
   simplest structure that scales to many tools; reuses `state.ts` and its tests.
2. Same with TanStack Router: URLs and history add little in a desktop app, cost a dependency.
3. Gradual migration with React islands in the vanilla app: rejected, everything is redone.

## Architecture (as built in the foundation commit)

- `src/app/` shell: `App.tsx` (providers, sidebar, animated page swap on
  `transition.panelIn/panelOut` + `blur.panel`), `AppSidebar.tsx`, `navigation.tsx`
  (`ViewId = "home" | "integrations" | "settings" | "tool:<id>"`), `config.tsx` (shared CLI config).
- `src/tools/registry.tsx` + `types.ts`: `ToolDefinition { id, name, tagline, category, icon, status, Page? }`.
- `src/folio/`: `folio.tsx` (`FolioProvider`, `useFolio(): { messages, say, dismiss, clear, playSound }`),
  `sounds.ts` (semantic names: message, success, error, click, drop, toggle), `FolioFeed.tsx`.
- `src/settings/preferences.tsx`: localStorage prefs (theme, sounds on/volume, Obsidian on).
- `src/brand/Logo.tsx`: `LogoMark`, `Wordmark`.
- Pure logic stays in `src/state.ts` (tested with `bun test`), Tauri calls in `src/api.ts`.

## Left to the builders

Page layouts, copy in Folio's voice (Brazilian Portuguese), mascot design, which extra animated
icons to add, exact sounds per interaction, the final logo and the generated app icons.
