import { motion, useReducedMotion, type Transition } from "framer-motion";
import { useRef, type ReactNode } from "react";

/**
 * Shared motion tokens for ValoUtils (following charles-ux-animation):
 * - Ease-out for entering/leaving/answering input: cubic-bezier(0.32, 0.72, 0, 1)
 * - Ease-in-out for moving/resizing in place: cubic-bezier(0.77, 0, 0.175, 1)
 * - Critically damped springs (bounce: 0) for interruptible shared-element indicators
 * - Instant (duration: 0) for keyboard navigation and prefers-reduced-motion
 */
export const MOTION = {
	easeEnter: [0.32, 0.72, 0, 1] as const,
	easeMove: [0.77, 0, 0.175, 1] as const,
	tabIndicator: { type: "spring", duration: 0.26, bounce: 0 } as const,
	railIndicator: { type: "spring", duration: 0.28, bounce: 0 } as const,
	instant: { duration: 0 } as const,
	tabPanel: {
		distance: 12,
		duration: 0.2,
		ease: [0.32, 0.72, 0, 1] as const,
	},
	pageSheet: {
		distance: 10,
		duration: 0.22,
		ease: [0.32, 0.72, 0, 1] as const,
	},
} as const;

export type TabDirection = -1 | 0 | 1;

/**
 * Direction a tab or route switch moved: `1` forward (right/down), `-1`
 * backward (left/up), `0` unchanged or unknown index.
 */
export const tabDirection = (previousIndex: number, nextIndex: number): TabDirection => {
	if (previousIndex < 0 || nextIndex < 0 || previousIndex === nextIndex) return 0;
	return nextIndex > previousIndex ? 1 : -1;
};

/**
 * Next index for WAI-ARIA tablist keyboard navigation (horizontal or vertical).
 * Returns `null` when the key is not a navigation key or the list is empty.
 */
export const nextTabIndex = (
	currentIndex: number,
	count: number,
	key: string,
	orientation: "horizontal" | "vertical" = "horizontal",
): number | null => {
	if (count <= 0) return null;
	const safeCurrent = currentIndex >= 0 && currentIndex < count ? currentIndex : 0;
	const prevKey = orientation === "vertical" ? "ArrowUp" : "ArrowLeft";
	const nextKey = orientation === "vertical" ? "ArrowDown" : "ArrowRight";
	if (key === nextKey) return (safeCurrent + 1) % count;
	if (key === prevKey) return (safeCurrent - 1 + count) % count;
	if (key === "Home") return 0;
	if (key === "End") return count - 1;
	return null;
};

/** Returns an instant zero-duration transition for reduced motion or keyboard input. */
export const resolveTransition = (
	base: Transition,
	options: { reducedMotion?: boolean | null; instant?: boolean },
): Transition => (options.reducedMotion || options.instant ? MOTION.instant : base);

/**
 * Directional reveal for tab bodies and route sheets:
 * - Never animates on first mount (initial paint lands immediately).
 * - Slides 10–12px along the switch axis with a quick ease-out fade when
 *   switched via pointer; mounts the new panel on frame 1 (no exit wait).
 * - Snaps immediately for keyboard switches and prefers-reduced-motion.
 */
export const TabPanelContent = ({
	activeKey,
	index,
	axis = "x",
	instant = false,
	className = "",
	children,
}: {
	activeKey: string;
	index: number;
	axis?: "x" | "y";
	instant?: boolean;
	className?: string;
	children: ReactNode;
}) => {
	const reducedMotion = useReducedMotion();
	const stateRef = useRef<{ key: string; index: number; direction: TabDirection; moved: boolean }>({
		key: activeKey,
		index,
		direction: 0,
		moved: false,
	});

	if (stateRef.current.key !== activeKey) {
		stateRef.current = {
			key: activeKey,
			index,
			direction: tabDirection(stateRef.current.index, index),
			moved: true,
		};
	}

	const spec = axis === "y" ? MOTION.pageSheet : MOTION.tabPanel;
	const shouldAnimate = stateRef.current.moved && !reducedMotion && !instant;
	const offset = shouldAnimate ? stateRef.current.direction * spec.distance : 0;

	return (
		<motion.div
			key={activeKey}
			initial={shouldAnimate ? { opacity: 0, [axis]: offset } : false}
			animate={{ opacity: 1, [axis]: 0 }}
			transition={
				shouldAnimate
					? { duration: spec.duration, ease: spec.ease }
					: MOTION.instant
			}
			className={className}
		>
			{children}
		</motion.div>
	);
};
