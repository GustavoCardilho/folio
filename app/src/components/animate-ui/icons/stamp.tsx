'use client';

import { motion, type Variants } from 'motion/react';

import {
  getVariants,
  useAnimateIconContext,
  IconWrapper,
  type IconProps,
} from '@animate-ui/react/icons';

type StampProps = IconProps<keyof typeof animations>;

const animations = {
  default: {
    group: {
      initial: { y: 0 },
      animate: { y: [0, -2.5, 1.5, 0], transition: { duration: 0.55, ease: 'easeInOut' } },
    },
    base: {},
  } satisfies Record<string, Variants>,
} as const;

function IconComponent({ size, ...props }: StampProps) {
  const { controls } = useAnimateIconContext();
  const variants = getVariants(animations);

  return (
    <motion.svg
      xmlns="http://www.w3.org/2000/svg"
      width={size}
      height={size}
      viewBox="0 0 24 24"
      fill="none"
      stroke="currentColor"
      strokeWidth={2}
      strokeLinecap="round"
      strokeLinejoin="round"
      {...props}
    >
      <motion.g variants={variants.group} initial="initial" animate={controls}>
        <path d="M5 13h14" />
        <path d="M5 13a2 2 0 0 0-2 2v1a2 2 0 0 0 2 2h14a2 2 0 0 0 2-2v-1a2 2 0 0 0-2-2" />
        <path d="M10 13V9.5a2.5 2.5 0 0 1-.8-1.8 3 3 0 1 1 5.6 0 2.5 2.5 0 0 1-.8 1.8V13" />
      </motion.g>
      <motion.path d="M5 22h14" variants={variants.base} initial="initial" animate={controls} />
    </motion.svg>
  );
}

function Stamp(props: StampProps) {
  return <IconWrapper icon={IconComponent} {...props} />;
}

export { animations, Stamp, Stamp as StampIcon, type StampProps };
