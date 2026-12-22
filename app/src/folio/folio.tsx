import {
  createContext,
  useCallback,
  useContext,
  useMemo,
  useRef,
  useState,
  type ReactNode,
} from "react";

import { usePreferences } from "@/settings/preferences";
import { withoutPageOffers } from "./feed";
import { playNamedSound, type SoundName } from "./sounds";

/**
 * "Folio speaking": the app's single channel for notices, results and errors.
 * Any screen calls `say(...)`; the feed renders it as a chat bubble from the
 * Folio mascot and plays the matching sound.
 */
export type FolioTone = "info" | "success" | "warning" | "error" | "celebrate";

export interface FolioAction {
  label: string;
  onSelect: () => void;
}

export interface FolioMessage {
  id: string;
  tone: FolioTone;
  /** Short, friendly sentence in Folio's voice. */
  text: string;
  /** Optional technical detail (an error message, a path). */
  detail?: string;
  actions?: FolioAction[];
  /** Only makes sense on the page where it was said: gone once the user leaves it. */
  pageOffer?: boolean;
  createdAt: number;
}

export interface SayInput {
  tone?: FolioTone;
  text: string;
  detail?: string;
  actions?: FolioAction[];
  /** Take the message away when the user goes to another page. */
  pageOffer?: boolean;
  /** Override the tone's default sound, or `false` for silence. */
  sound?: SoundName | false;
}

const TONE_SOUND: Record<FolioTone, SoundName> = {
  info: "message",
  success: "success",
  celebrate: "success",
  warning: "message",
  error: "error",
};

/** Oldest messages beyond this are dropped from the feed. */
const MAX_MESSAGES = 30;

interface FolioContextValue {
  messages: FolioMessage[];
  say: (input: SayInput) => string;
  dismiss: (id: string) => void;
  clear: () => void;
  dismissPageOffers: () => void;
  /** Play a UI sound, honoring the user's sound preferences. */
  playSound: (name: SoundName) => void;
}

const FolioContext = createContext<FolioContextValue | null>(null);

export function FolioProvider({ children }: { children: ReactNode }) {
  const { preferences } = usePreferences();
  const [messages, setMessages] = useState<FolioMessage[]>([]);
  const counter = useRef(0);

  // Keep the latest preferences readable from stable callbacks.
  const prefsRef = useRef(preferences);
  prefsRef.current = preferences;

  const playSound = useCallback((name: SoundName) => {
    const prefs = prefsRef.current;
    if (!prefs.soundsEnabled) return;
    playNamedSound(name, prefs.soundVolume);
  }, []);

  const say = useCallback(
    (input: SayInput) => {
      counter.current += 1;
      const tone = input.tone ?? "info";
      const message: FolioMessage = {
        id: `msg-${Date.now()}-${counter.current}`,
        tone,
        text: input.text,
        detail: input.detail,
        actions: input.actions,
        pageOffer: input.pageOffer,
        createdAt: Date.now(),
      };
      setMessages((prev) => [...prev, message].slice(-MAX_MESSAGES));
      if (input.sound !== false) playSound(input.sound ?? TONE_SOUND[tone]);
      return message.id;
    },
    [playSound],
  );

  const dismiss = useCallback((id: string) => {
    setMessages((prev) => prev.filter((m) => m.id !== id));
  }, []);

  const clear = useCallback(() => setMessages([]), []);
  const dismissPageOffers = useCallback(() => setMessages(withoutPageOffers), []);

  const value = useMemo(
    () => ({ messages, say, dismiss, clear, dismissPageOffers, playSound }),
    [messages, say, dismiss, clear, dismissPageOffers, playSound],
  );

  return <FolioContext.Provider value={value}>{children}</FolioContext.Provider>;
}

export function useFolio(): FolioContextValue {
  const ctx = useContext(FolioContext);
  if (!ctx) throw new Error("useFolio must be used inside FolioProvider");
  return ctx;
}
