import i18n from "i18next";
import type { ChatChannel } from "@/types/chat";
import { LayoutGroup, motion, useReducedMotion } from "framer-motion";
import { useId, useRef, useState, type KeyboardEvent } from "react";
import { MOTION, nextTabIndex, resolveTransition } from "@/util/motion";

type ChannelAvailability = Record<ChatChannel, boolean>;
type ChannelLabels = Record<ChatChannel, string>;

export const visibleChatChannels: ChatChannel[] = ["friends", "party", "team", "all"];

const tabClass = (active: boolean) =>
	`press-flat relative flex h-7 min-w-0 flex-auto items-center justify-center gap-1 rounded-[6px] px-1.5 text-[11px] whitespace-nowrap font-medium outline-none transition-colors duration-150 focus-visible:shadow-[0_0_0_2px_var(--accent-soft)] ${
		active
			? "text-(--text-primary)"
			: "text-(--text-muted) hover:text-(--text-secondary)"
	}`;

/**
 * Chat's channels as one row of tabs at the top of the side panel. It used to
 * be a second icon rail beside the app's own; tabs give that width back to the
 * conversation. A green dot marks a room that is live right now.
 */
export const ChatChannelRail = ({
	selected,
	available,
	labels,
	onSelect,
	history,
}: {
	/** No channel is highlighted while `history.active`. */
	selected: ChatChannel;
	available: ChannelAvailability;
	labels: ChannelLabels;
	onSelect: (channel: ChatChannel) => void;
	/** Saved match chat, after the live channels. */
	history?: { active: boolean; label: string; count: number; onOpen: () => void };
}) => {
	const groupId = useId();
	const reducedMotion = useReducedMotion();
	const [instant, setInstant] = useState(false);
	const buttonRefs = useRef<(HTMLButtonElement | null)[]>([]);
	const totalCount = visibleChatChannels.length + (history ? 1 : 0);
	const pillTransition = resolveTransition(MOTION.tabIndicator, {
		reducedMotion,
		instant,
	});

	const activateIndex = (index: number, viaKeyboard: boolean) => {
		setInstant(viaKeyboard);
		if (index < visibleChatChannels.length) {
			onSelect(visibleChatChannels[index]!);
		} else if (history) {
			history.onOpen();
		}
		if (viaKeyboard) buttonRefs.current[index]?.focus();
	};

	const handleKeyDown = (index: number) => (event: KeyboardEvent<HTMLButtonElement>) => {
		const next = nextTabIndex(index, totalCount, event.key, "horizontal");
		if (next === null) return;
		event.preventDefault();
		activateIndex(next, true);
	};

	return (
		<LayoutGroup id={groupId}>
			<nav
				aria-label={i18n.t("chat.channels")}
				className="mx-2.5 mt-3 mb-2 flex shrink-0 items-center gap-0.5 rounded-[9px] border border-(--border) bg-(--control) p-0.5"
			>
				{visibleChatChannels.map((id, index) => {
					const active = selected === id && !history?.active;
					const live = id !== "friends" && available[id];
					return (
						<button
							key={id}
							ref={(element) => {
								buttonRefs.current[index] = element;
							}}
							type="button"
							aria-pressed={active}
							data-channel-available={String(available[id])}
							onClick={() => activateIndex(index, false)}
							onKeyDown={handleKeyDown(index)}
							className={tabClass(active)}
						>
							{active && (
								<motion.span
									layoutId={`${groupId}-pill`}
									aria-hidden="true"
									data-channel-pill=""
									transition={pillTransition}
									className="pointer-events-none absolute inset-0 rounded-[6px] bg-(--surface) shadow-[0_1px_2px_rgba(0,0,0,0.3)]"
								/>
							)}
							<span className="relative z-10">{labels[id]}</span>
							{live && (
								<span
									aria-hidden="true"
									className="relative z-10 size-1.5 shrink-0 rounded-full bg-(--signal-pos)"
								/>
							)}
							{!available[id] && id !== "friends" && (
								<span className="sr-only">{`${labels[id]} unavailable`}</span>
							)}
						</button>
					);
				})}
				{history && (
					<>
						<span aria-hidden="true" className="mx-0.5 h-4 w-px shrink-0 bg-(--border)" />
						<button
							ref={(element) => {
								buttonRefs.current[visibleChatChannels.length] = element;
							}}
							type="button"
							aria-pressed={history.active}
							data-chat-history=""
							onClick={() => activateIndex(visibleChatChannels.length, false)}
							onKeyDown={handleKeyDown(visibleChatChannels.length)}
							className={tabClass(history.active)}
						>
							{history.active && (
								<motion.span
									layoutId={`${groupId}-pill`}
									aria-hidden="true"
									data-channel-pill=""
									transition={pillTransition}
									className="pointer-events-none absolute inset-0 rounded-[6px] bg-(--surface) shadow-[0_1px_2px_rgba(0,0,0,0.3)]"
								/>
							)}
							<span className="relative z-10">{history.label}</span>
							{history.count > 0 && (
								<span className="relative z-10 shrink-0 text-[10px] text-(--text-muted) [font-variant-numeric:tabular-nums]">
									{history.count}
								</span>
							)}
						</button>
					</>
				)}
			</nav>
		</LayoutGroup>
	);
};
