import { useEffect, useRef, useState } from "react";
import { AnimatePresence, motion, stagger, useAnimate } from "motion/react";
import { blur, transition, useShouldReduceMotion, useTempoTransition } from "@animate-ui/react/utils/motion";

import { cn } from "@/lib/utils";
import type { MascotExpression } from "./feed";

export type { MascotExpression } from "./feed";

/** Paper stays paper in both themes, like the page in the logo. */
const PAPER = "oklch(0.99 0.006 80)";
const INK = "oklch(0.27 0.02 40)";

/**
 * Folio, the mascot: the logo's folded page with a face. It blinks on its
 * own, changes its face with `expression`, and reacts (hops, bounces with
 * sparkles, shivers) each time `animate` changes to a new value.
 */
export function Mascot({
  expression = "happy",
  animate,
  size = 32,
  className,
  title,
}: {
  expression?: MascotExpression;
  /** Any value; each new one plays the expression's reaction. */
  animate?: string | number;
  size?: number;
  className?: string;
  /** Accessible name; decorative (hidden) when omitted. */
  title?: string;
}) {
  const reduce = useShouldReduceMotion();
  const [scope, play] = useAnimate<SVGSVGElement>();
  const played = useRef<string | number | undefined>(undefined);
  const swap = useTempoTransition(transition.swap);

  useEffect(() => {
    if (animate === undefined || animate === played.current) return;
    played.current = animate;
    if (reduce || !scope.current) return;
    react(play, expression);
    // The reaction belongs to the trigger, not to later expression changes.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [animate, reduce]);

  const blinks = expression !== "celebrating";

  return (
    <motion.svg
      ref={scope}
      viewBox="0 0 32 32"
      width={size}
      height={size}
      overflow="visible"
      className={cn("shrink-0", className)}
      role={title ? "img" : undefined}
      aria-label={title}
      aria-hidden={title ? undefined : true}
    >
      <g data-part="body" style={{ transformBox: "fill-box", transformOrigin: "50% 100%" }}>
        {/* Page with a folded corner: the logo's silhouette. */}
        <path
          d="M8 3h11l7 7v17a2 2 0 0 1-2 2H8a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2z"
          fill={PAPER}
          stroke="var(--primary)"
          strokeWidth="1.6"
          strokeLinejoin="round"
        />
        <path d="M19 3v5a2 2 0 0 0 2 2h5z" fill="var(--primary)" stroke="var(--primary)" strokeWidth="1.6" strokeLinejoin="round" />

        {/* Cheeks */}
        <circle cx="10.4" cy="20.6" r="1.3" fill="var(--primary)" opacity="0.3" />
        <circle cx="21.6" cy="20.6" r="1.3" fill="var(--primary)" opacity="0.3" />

        <AnimatePresence initial={false} mode="popLayout">
          <motion.g
            key={expression}
            initial={{ opacity: 0, filter: blur.icon }}
            animate={{ opacity: 1, filter: "blur(0px)", transition: swap }}
            exit={{ opacity: 0, filter: blur.icon, transition: swap }}
          >
            <Face expression={expression} blinks={blinks && !reduce} />
          </motion.g>
        </AnimatePresence>
      </g>

      {/* Sparkles: hidden until a celebration pops them. */}
      <g data-part="sparkles" fill="var(--warning)">
        <Sparkle x={2.6} y={6.5} />
        <Sparkle x={29.6} y={15} small />
        <Sparkle x={2.8} y={23} small />
      </g>
    </motion.svg>
  );
}

function Sparkle({ x, y, small = false }: { x: number; y: number; small?: boolean }) {
  const r = small ? 2.4 : 3.4;
  const k = r * 0.28;
  return (
    <path
      className="sparkle"
      d={`M${x} ${y - r}L${x + k} ${y - k}L${x + r} ${y}L${x + k} ${y + k}L${x} ${y + r}L${x - k} ${y + k}L${x - r} ${y}L${x - k} ${y - k}Z`}
      opacity="0"
      style={{ transformBox: "fill-box", transformOrigin: "50% 50%" }}
    />
  );
}

/** Eyes that blink at a slightly different pace per mascot, so a stack never blinks in sync. */
function Eyes({ dx = 0, dy = 0, blinks }: { dx?: number; dy?: number; blinks: boolean }) {
  const [period] = useState(() => 3.2 + Math.random() * 2.4);
  return (
    <motion.g
      style={{ transformBox: "fill-box", transformOrigin: "50% 50%" }}
      animate={blinks ? { scaleY: [1, 1, 0.1, 1] } : { scaleY: 1 }}
      transition={
        blinks
          ? { duration: period, times: [0, 0.94, 0.97, 1], repeat: Infinity, ease: "easeInOut" }
          : { duration: 0 }
      }
    >
      <ellipse cx={12.6 + dx} cy={16.4 + dy} rx="1.35" ry="1.75" fill={INK} />
      <ellipse cx={19.4 + dx} cy={16.4 + dy} rx="1.35" ry="1.75" fill={INK} />
    </motion.g>
  );
}

const STROKE = { fill: "none", stroke: INK, strokeWidth: 1.3, strokeLinecap: "round", strokeLinejoin: "round" } as const;

function Face({ expression, blinks }: { expression: MascotExpression; blinks: boolean }) {
  switch (expression) {
    case "resting":
      return (
        <>
          <Eyes dy={0.3} blinks={blinks} />
          <path d="M13.9 20.6q2.1 1.7 4.2 0" {...STROKE} />
        </>
      );
    case "listening":
      return (
        <>
          {/* Attentive, slightly perked eyes with a warm open grin */}
          <Eyes dx={-0.35} dy={-0.25} blinks={blinks} />
          <circle cx="11.9" cy="15.4" r="0.5" fill={PAPER} />
          <circle cx="18.7" cy="15.4" r="0.5" fill={PAPER} />
          <path d="M13.2 20.1q2.8 2.9 5.6 0" {...STROKE} />
        </>
      );
    case "working":
      return (
        <>
          {/* Focused brows and a tiny animated spark dot */}
          <path d="M11 13.7l2.6.6M21 13.7l-2.6.6" {...STROKE} />
          <Eyes dy={0.3} blinks={blinks} />
          <path d="M14.2 21.4q1.8.8 3.6 0" {...STROKE} />
          <motion.circle
            cx="26.5"
            cy="8"
            r="1.6"
            fill="var(--warning)"
            animate={blinks ? { opacity: [0.35, 1, 0.35], scale: [0.8, 1.15, 0.8] } : { opacity: 0.9 }}
            transition={{ duration: 1.1, repeat: Infinity, ease: "easeInOut" }}
          />
        </>
      );
    case "celebrating":
      return (
        <>
          {/* ^ ^ eyes and a wide open smile */}
          <path d="M11.2 17.2q1.4-2.2 2.8 0M18 17.2q1.4-2.2 2.8 0" {...STROKE} />
          <path d="M13 19.8h6q0 3.6-3 3.6t-3-3.6z" fill={INK} />
          <path d="M14.4 22.4q1.6-1 3.2 0" fill="none" stroke="var(--primary)" strokeWidth="1" strokeLinecap="round" />
        </>
      );
    case "worried":
      return (
        <>
          <path d="M10.8 14.4l2.8-1.1M21.2 14.4l-2.8-1.1" {...STROKE} />
          <Eyes dy={0.6} blinks={blinks} />
          <path d="M13.4 22.6q2.6-2.2 5.2 0" {...STROKE} />
          {/* A drop of sweat on the folded corner side */}
          <path d="M24 13.6q1.3 1.8 0 2.6q-1.3-.8 0-2.6z" fill="oklch(0.78 0.09 230)" />
        </>
      );
    case "thinking":
      return (
        <>
          <path d="M18.3 13.4q1.3-.9 2.6-.3" {...STROKE} />
          <Eyes dx={0.6} dy={-0.4} blinks={blinks} />
          <path d="M14.2 21.6h3.8" {...STROKE} />
        </>
      );
    case "talking":
      return (
        <>
          <Eyes blinks={blinks} />
          <motion.ellipse
            cx="16"
            cy="21.2"
            rx="1.4"
            ry="1.1"
            fill={INK}
            style={{ transformBox: "fill-box", transformOrigin: "50% 50%" }}
            animate={blinks ? { scaleY: [1, 0.45, 1] } : undefined}
            transition={{ duration: 0.36, repeat: Infinity, ease: "easeInOut" }}
          />
        </>
      );
    default:
      return (
        <>
          <Eyes blinks={blinks} />
          <path d="M13.4 20.4q2.6 2.6 5.2 0" {...STROKE} />
        </>
      );
  }
}

type Play = ReturnType<typeof useAnimate<SVGSVGElement>>[1];

/** One-off reactions. Mascot motion is its own character, so its values live here. */
function react(play: Play, expression: MascotExpression) {
  const body = '[data-part="body"]';
  switch (expression) {
    case "celebrating":
      play(body, { y: [0, -5, 0, -2, 0], rotate: [0, -6, 5, -2, 0] }, { duration: 0.75, ease: "easeOut" });
      play(
        ".sparkle",
        { opacity: [0, 1, 1, 0], scale: [0.2, 1.25, 1, 0.6], rotate: [0, 45, 90, 120] },
        { duration: 1.1, ease: "easeOut", delay: stagger(0.09, { startDelay: 0.08 }) },
      );
      return;
    case "worried":
      play(body, { x: [0, -1.4, 1.4, -1, 1, 0] }, { duration: 0.45, ease: "easeInOut" });
      return;
    case "thinking":
      play(body, { rotate: [0, -6, 0] }, { duration: 0.6, ease: "easeInOut" });
      return;
    case "working":
      play(body, { y: [0, -2, 0, -1.5, 0] }, { duration: 0.55, ease: "easeInOut" });
      return;
    case "listening":
      play(body, { rotate: [0, 4, 0] }, { duration: 0.4, ease: "easeOut" });
      return;
    case "resting":
    case "talking":
      return;
    default:
      play(body, { y: [0, -2.5, 0] }, { duration: 0.36, ease: "easeOut" });
  }
}
