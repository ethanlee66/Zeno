import type { Transition } from "motion/react";

/** Shared Zeno motion presets: calm, tactile, interruptible springs harmonized with warm-stone UI. */

export const EASE_OUT = [0.16, 1, 0.3, 1] as const;
export const EASE_OUT_STRONG = [0.23, 1, 0.32, 1] as const;

/** Crisp zero-wobble spring for sliding tabs, pills, and navigation rails. */
export const SPRING_SNAPPY: Transition = {
  type: "spring",
  stiffness: 520,
  damping: 38,
  mass: 0.9,
};

/** Smooth FLIP spring for list item reflow, cross-section glides, and composer transitions. */
export const SPRING_LAYOUT: Transition = {
  type: "spring",
  stiffness: 400,
  damping: 34,
  mass: 0.95,
};

/** Light tactile spring for floating buttons, badges, thumbnails, and checkmark morphs. */
export const SPRING_POP: Transition = {
  type: "spring",
  stiffness: 480,
  damping: 28,
  mass: 0.8,
};

export const FAST_EASE: Transition = {
  duration: 0.16,
  ease: EASE_OUT,
};
