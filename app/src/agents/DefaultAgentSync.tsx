import { useEffect } from "react";

import { useChat } from "@/folio/chat";
import { flowSetDefaultAgent } from "@/flows/api";
import { usePreferences } from "@/settings/preferences";
import { flowDefaultAgent } from "./agents";

/** Tells the flow engine which agent the user prefers, at start and on every change. */
export function DefaultAgentSync() {
  const { agents } = useChat();
  const { preferences } = usePreferences();
  const agent = flowDefaultAgent(agents, preferences.preferredAgent);
  useEffect(() => {
    // Outside Tauri there is no engine to tell.
    flowSetDefaultAgent(agent).catch(() => {});
  }, [agent]);
  return null;
}
