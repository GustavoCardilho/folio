import { motion, type Variants } from "motion/react";

import {
  getVariants,
  IconWrapper,
  useAnimateIconContext,
  type IconProps,
} from "@animate-ui/react/icons";
import {
  ReducedMotionConfig,
  spring,
  transition,
  useShouldReduceMotion,
  useTempoTransition,
} from "@animate-ui/react/utils/motion";
import { cn } from "@/lib/utils";

import {
  COLORS,
  F_MIDDLE,
  F_STEM,
  F_STROKE,
  F_TOP,
  FLAP_FLAT,
  FLAP_FOLDED,
  MARK_VIEWBOX,
  PAGE_PATH,
  SPARK_PATH,
  TILE,
} from "./mark";

/**
 * Folio mark: a sheet with a folded corner on a coral tile, its text lines
 * drawing an "F". The tile and the "F" follow `--primary`, so the mark
 * adapts to the theme on its own.
 */
export function LogoMark({ className, size = 24 }: { className?: string; size?: number }) {
  return (
    <svg
      viewBox={MARK_VIEWBOX}
      width={size}
      height={size}
      className={cn("shrink-0", className)}
      aria-hidden="true"
    >
      <rect width={TILE.size} height={TILE.size} rx={TILE.radius} fill="var(--primary)" />
      <path d={PAGE_PATH} fill={COLORS.paper} />
      <path d={FLAP_FOLDED} fill={COLORS.flap} />
      <path
        d={`${F_STEM}${F_TOP}${F_MIDDLE}`}
        fill="none"
        stroke="var(--primary)"
        strokeWidth={F_STROKE}
        strokeLinecap="round"
      />
      <path d={SPARK_PATH} fill={COLORS.paper} opacity={0.9} />
    </svg>
  );
}

/**
 * The name, lowercase in Fraunces, with the dot of the "i" in coral: the one
 * brand accent in the word. Screen readers get "Folio".
 */
export function Wordmark({ className }: { className?: string }) {
  return (
    <span className={cn("font-heading text-lg leading-none font-semibold tracking-tight", className)}>
      <span className="sr-only">Folio</span>
      <span aria-hidden="true">
        fol
        <span className="relative">
          ı
          <span className="absolute top-[0.19em] left-1/2 size-[0.19em] -translate-x-1/2 rounded-full bg-primary" />
        </span>
        o
      </span>
    </span>
  );
}

/* The corner turns over on a lively spring (it settles with a small bounce),
 * the sheet leans in, the spark twinkles. Icon motion lives in the icon,
 * like Animate UI's own icons (icons.md); speed, tempo and reduced motion
 * still reach it through IconWrapper. */
const FOLD = { type: "spring", stiffness: 320, damping: 17 } as const;
const LEAN = { type: "spring", stiffness: 260, damping: 18 } as const;
const FLAP_TINT = { duration: 0.18, ease: "easeInOut", delay: 0.04 } as const;

const animations = {
  default: {
    sheetGroup: {
      initial: { rotate: 0, transition: LEAN },
      animate: { rotate: -6, transition: LEAN },
    },
    flap: {
      initial: {
        d: FLAP_FOLDED,
        fill: COLORS.flap,
        stroke: COLORS.flap,
        transition: { ...FOLD, fill: FLAP_TINT, stroke: FLAP_TINT },
      },
      animate: {
        d: FLAP_FLAT,
        fill: COLORS.paper,
        stroke: COLORS.paper,
        transition: { ...FOLD, fill: FLAP_TINT, stroke: FLAP_TINT },
      },
    },
    spark: {
      initial: { scale: 1, rotate: 0 },
      animate: {
        scale: [1, 0.6, 1.3, 1],
        rotate: [0, 90],
        transition: { duration: 0.6, ease: "easeInOut", delay: 0.08 },
      },
    },
  } satisfies Record<string, Variants>,
} as const;

type AnimatedLogoMarkProps = IconProps<keyof typeof animations>;

function AnimatedMark({ size, className, ...props }: AnimatedLogoMarkProps) {
  const { controls } = useAnimateIconContext();
  const variants = getVariants(animations);
  const reduce = useShouldReduceMotion();
  // On mount: the tile pops in, then the "F" writes itself on the sheet.
  const pop = useTempoTransition(spring.entrance);
  const write = useTempoTransition(transition.check);

  return (
    <motion.svg
      xmlns="http://www.w3.org/2000/svg"
      viewBox={MARK_VIEWBOX}
      width={size}
      height={size}
      className={cn("shrink-0 overflow-visible", className)}
      aria-hidden="true"
      initial="initial"
      animate={controls}
      {...props}
    >
      <motion.g
        style={{ transformBox: "view-box", transformOrigin: "16px 16px" }}
        initial={{ scale: reduce ? 1 : 0.6, opacity: 0 }}
        animate={{ scale: 1, opacity: 1 }}
        transition={{ ...pop, opacity: transition.fade }}
      >
        <rect width={TILE.size} height={TILE.size} rx={TILE.radius} fill="var(--primary)" />
        <motion.g
          style={{ transformBox: "view-box", transformOrigin: "16px 16px" }}
          variants={variants.sheetGroup}
          initial="initial"
          animate={controls}
        >
          <path d={PAGE_PATH} fill={COLORS.paper} />
          {/* The stroke, in the flap's own color, hides the seam along the fold. */}
          <motion.path
            strokeWidth={0.3}
            strokeLinejoin="round"
            variants={variants.flap}
            initial="initial"
            animate={controls}
          />
          {[F_STEM, F_TOP, F_MIDDLE].map((d, i) => (
            <motion.path
              key={d}
              d={d}
              fill="none"
              stroke="var(--primary)"
              strokeWidth={F_STROKE}
              strokeLinecap="round"
              initial={reduce ? false : { pathLength: 0, opacity: 0 }}
              animate={{ pathLength: 1, opacity: 1 }}
              transition={{ ...write, delay: write.delay! + i * 0.08 }}
            />
          ))}
        </motion.g>
        <motion.path
          d={SPARK_PATH}
          fill={COLORS.paper}
          opacity={0.9}
          style={{ transformBox: "fill-box", transformOrigin: "center" }}
          variants={variants.spark}
          initial="initial"
          animate={controls}
        />
      </motion.g>
    </motion.svg>
  );
}

/**
 * The mark, alive: it pops in on mount and writes its "F"; on hover (its own
 * `animateOnHover`, or an `<AnimateIcon animateOnHover asChild>` around a
 * button) the folded corner turns flat with a spring and folds back on leave.
 */
export function AnimatedLogoMark({ size = 24, ...props }: AnimatedLogoMarkProps) {
  return (
    <ReducedMotionConfig remount>
      <IconWrapper icon={AnimatedMark} size={size} {...props} />
    </ReducedMotionConfig>
  );
}
