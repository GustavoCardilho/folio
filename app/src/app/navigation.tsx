import { createContext, useContext, useMemo, useState, type ReactNode } from "react";

/**
 * In-app navigation without a router: a desktop window has no address bar.
 * A view is either a tool id from the registry or one of the system pages.
 */
export type SystemView = "home" | "integrations" | "settings";
export type ViewId = SystemView | `tool:${string}`;

interface NavigationValue {
  view: ViewId;
  navigate: (view: ViewId) => void;
}

const NavigationContext = createContext<NavigationValue | null>(null);

export function NavigationProvider({
  initial = "home",
  children,
}: {
  initial?: ViewId;
  children: ReactNode;
}) {
  const [view, navigate] = useState<ViewId>(initial);
  const value = useMemo(() => ({ view, navigate }), [view]);
  return <NavigationContext.Provider value={value}>{children}</NavigationContext.Provider>;
}

export function useNavigation(): NavigationValue {
  const ctx = useContext(NavigationContext);
  if (!ctx) throw new Error("useNavigation must be used inside NavigationProvider");
  return ctx;
}

export function toolView(id: string): ViewId {
  return `tool:${id}`;
}
