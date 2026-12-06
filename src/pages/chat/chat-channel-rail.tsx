import type { ChatChannel } from "@/types/chat";

type ChannelAvailability = Record<ChatChannel, boolean>;
type ChannelLabels = Record<ChatChannel, string>;

export const visibleChatChannels: ChatChannel[] = ["friends", "party", "team", "all"];

const tabClass = (active: boolean) =>
	`relative flex h-7 min-w-0 flex-auto items-center justify-center gap-1 rounded-[6px] px-1.5 text-[11px] whitespace-nowrap font-medium outline-none transition-[color,background-color,box-shadow] duration-150 focus-visible:shadow-[0_0_0_2px_var(--accent-soft)] ${
		active
			? "bg-(--surface) text-(--text-primary) shadow-[0_1px_2px_rgba(0,0,0,0.3)]"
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
}) => (
	<nav
		aria-label="Chat channels"
		className="mx-2.5 mt-3 mb-2 flex shrink-0 items-center gap-0.5 rounded-[9px] border border-(--border) bg-(--control) p-0.5"
	>
		{visibleChatChannels.map((id) => {
			const active = selected === id && !history?.active;
			const live = id !== "friends" && available[id];
			return (
				<button
					key={id}
					type="button"
					aria-pressed={active}
					data-channel-available={String(available[id])}
					onClick={() => onSelect(id)}
					className={tabClass(active)}
				>
					<span>{labels[id]}</span>
					{live && <span aria-hidden="true" className="size-1.5 shrink-0 rounded-full bg-(--signal-pos)" />}
					{!available[id] && id !== "friends" && <span className="sr-only">{`${labels[id]} unavailable`}</span>}
				</button>
			);
		})}
		{history && (
			<>
				<span aria-hidden="true" className="mx-0.5 h-4 w-px shrink-0 bg-(--border)" />
				<button
					type="button"
					aria-pressed={history.active}
					data-chat-history=""
					onClick={history.onOpen}
					className={tabClass(history.active)}
				>
					<span>{history.label}</span>
					{history.count > 0 && (
						<span className="shrink-0 text-[10px] text-(--text-muted) [font-variant-numeric:tabular-nums]">{history.count}</span>
					)}
				</button>
			</>
		)}
	</nav>
);
