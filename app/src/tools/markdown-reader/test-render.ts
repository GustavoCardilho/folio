import { renderToStaticMarkup } from "react-dom/server";

import { toTree } from "./parse";
import { renderTree } from "./render";

/** For tests: a note as the HTML its elements would give, without the page's own components. */
export function render(markdown: string): string {
  // React's server renderer adds preload hints for images; the app never uses it.
  return renderToStaticMarkup(renderTree(toTree(markdown))).replace(/<link rel="preload"[^>]*>/g, "");
}
