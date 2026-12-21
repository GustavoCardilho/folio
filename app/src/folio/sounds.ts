import { playSound } from "@/lib/sound-engine";
import type { SoundAsset } from "@/lib/sound-types";
import { clickSoftSound } from "@/sounds/click-soft";
import { drop001Sound } from "@/sounds/drop-001";
import { errorBuzzSound } from "@/sounds/error-buzz";
import { notificationPopSound } from "@/sounds/notification-pop";
import { successChimeSound } from "@/sounds/success-chime";
import { toggle001Sound } from "@/sounds/toggle-001";

/**
 * The app's sound vocabulary. Name sounds by what they mean, not by the file,
 * so swapping a sample never touches the call sites.
 */
export const SOUNDS = {
  message: notificationPopSound,
  success: successChimeSound,
  error: errorBuzzSound,
  click: clickSoftSound,
  drop: drop001Sound,
  toggle: toggle001Sound,
} satisfies Record<string, SoundAsset>;

export type SoundName = keyof typeof SOUNDS;

/** Play a named sound at the given volume. Never throws: sound is decoration. */
export function playNamedSound(name: SoundName, volume: number): void {
  playSound(SOUNDS[name].dataUri, { volume }).catch(() => {
    // Audio can be unavailable (no output device, autoplay policy). Ignore.
  });
}
