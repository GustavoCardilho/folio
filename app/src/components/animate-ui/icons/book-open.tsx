'use client';

import { motion, type Variants } from 'motion/react';

import {
  getVariants,
  useAnimateIconContext,
  IconWrapper,
  type IconProps,
} from '@animate-ui/react/icons';

type BookOpenProps = IconProps<keyof typeof animations>;

const animations = {
  default: {
    left: {
      initial: { scaleX: 1, transformOrigin: '100% 50%' },
      animate: {
        scaleX: [1, 0.72, 1],
        transformOrigin: '100% 50%',
        transition: { duration: 0.6, ease: 'easeInOut' },
      },
    },
    right: {
      initial: { scaleX: 1, transformOrigin: '0% 50%' },
      animate: {
        scaleX: [1, 0.72, 1],
        transformOrigin: '0% 50%',
        transition: { duration: 0.6, ease: 'easeInOut' },
      },
    },
    spine: {},
  } satisfies Record<string, Variants>,
} as const;

function IconComponent({ size, ...props }: BookOpenProps) {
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
      <motion.path
        d="M12 7a4 4 0 0 0-4-4H3a1 1 0 0 0-1 1v13a1 1 0 0 0 1 1h6a3 3 0 0 1 3 3"
        variants={variants.left}
        initial="initial"
        animate={controls}
      />
      <motion.path
        d="M12 7a4 4 0 0 1 4-4h5a1 1 0 0 1 1 1v13a1 1 0 0 1-1 1h-6a3 3 0 0 0-3 3"
        variants={variants.right}
        initial="initial"
        animate={controls}
      />
      <motion.path
        d="M12 7v14"
        variants={variants.spine}
        initial="initial"
        animate={controls}
      />
    </motion.svg>
  );
}

function BookOpen(props: BookOpenProps) {
  return <IconWrapper icon={IconComponent} {...props} />;
}

export {
  animations,
  BookOpen,
  BookOpen as BookOpenIcon,
  type BookOpenProps,
  type BookOpenProps as BookOpenIconProps,
};
