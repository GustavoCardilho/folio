import { createContext } from "react";

import type { LinkTarget } from "./links";

/** What the elements inside a note need from the page around it. */
export interface NoteContextValue {
  notePath: string;
  follow: (target: LinkTarget) => void;
}

export const NoteContext = createContext<NoteContextValue>({ notePath: "", follow: () => {} });
