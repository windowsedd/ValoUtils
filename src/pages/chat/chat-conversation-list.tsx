import type { FriendConversation, FriendGameStatus } from "./chat-model";
import { formatClock } from "./chat-model";
import { FaMagnifyingGlass } from "react-icons/fa6";
import { PlayerCardAvatar } from "./player-card-avatar";
import type { ReactNode } from "react";
import { ChatListSkeleton } from "./chat-skeleton";

export type FriendStatusLabels = Record<FriendGameStatus, string>;

export const ChatConversationList = ({
	conversations,
	selectedCid,
	statusLabels,
	search,
	searchLabel,
	emptyLabel,
	markAsReadLabel,
	onSearchChange,
	onSelect,
	onMarkRead,
	pinned,
	loading,
	loadingLabel = "",
}: {
	conversations: FriendConversation[];
	selectedCid: string | null;
	statusLabels: FriendStatusLabels;
	search: string;
	searchLabel: string;
	emptyLabel: string;
	markAsReadLabel: string;
	onSearchChange: (value: string) => void;
	onSelect: (cid: string) => void;
	onMarkRead: (cid: string) => void;
	/** Rendered above the conversations, e.g. the Dummy Bot test chat. */
	pinned?: ReactNode;
	/** The first summary hasn't arrived: skeleton rows instead of the empty label. */
	loading?: boolean;
	loadingLabel?: string;
}) => (
	<aside className="flex min-h-0 flex-1 flex-col">
		<div className="px-2.5 pb-2">
			<label className="flex h-8 items-center gap-2 rounded-[6px] border border-(--border) bg-(--control) px-2.5 text-(--text-muted) transition-[border-color,box-shadow] duration-150 focus-within:border-(--accent) focus-within:shadow-[0_0_0_2px_var(--accent-soft)]">
				<FaMagnifyingGlass aria-hidden="true" className="text-[12px]" />
				<span className="sr-only">{searchLabel}</span>
				<input
					type="search"
					value={search}
					onChange={(event) => onSearchChange(event.target.value)}
					placeholder={searchLabel}
					className="min-w-0 flex-1 bg-transparent text-[12px] text-(--text-primary) outline-none placeholder:text-(--text-muted)"
				/>
			</label>
		</div>
		<div className="min-h-0 flex-1 overflow-y-auto px-1.5 pb-2">
			{pinned}
			{loading && conversations.length === 0 ? (
				<ChatListSkeleton label={loadingLabel} rows={5} />
			) : conversations.length === 0 ? (
				<p className="px-3 py-8 text-center text-[12px] text-(--text-muted)">{emptyLabel}</p>
			) : (
				conversations.map((conversation) => {
					const selected = selectedCid === conversation.cid;
					const unread = conversation.unreadCount > 0;
					return (
						// The unread badge is its own button, so it sits beside the row's
						// button rather than inside it (a button can't hold a button).
						<div key={conversation.cid} className="relative mb-0.5">
							<button
								type="button"
								aria-current={selected || undefined}
								onClick={() => onSelect(conversation.cid)}
								className={`relative flex w-full items-center gap-2.5 rounded-[8px] px-2 py-2 text-left outline-none transition-colors duration-150 focus-visible:shadow-[0_0_0_2px_var(--accent-soft)] ${
									selected
										? "bg-[rgba(128,100,233,0.15)]"
										: "hover:bg-(--surface-hover)"
								}`}
							>
								<PlayerCardAvatar
									cardId={conversation.playerCardId}
									name={conversation.title}
									className={`size-8 ${selected ? "ring-1 ring-(--accent-border)" : ""}`}
								/>
								<span className="min-w-0 flex-1">
									<span className="flex items-baseline gap-2">
										<span className="min-w-0 flex-1 truncate text-[12px] font-medium text-(--text-primary)">
											{conversation.title}
										</span>
										<span className="shrink-0 whitespace-nowrap text-[10px] text-(--text-muted) [font-variant-numeric:tabular-nums]">
											{formatClock(conversation.latestTime)}
										</span>
									</span>
									<span className={`mt-0.5 flex items-center gap-2 ${unread ? "pr-7" : ""}`}>
										<span className="min-w-0 flex-1 truncate text-[11px] text-(--text-muted)">
											{statusLabels[conversation.statusKey]}
										</span>
									</span>
								</span>
							</button>
							{unread && (
								<button
									type="button"
									data-unread-count={conversation.unreadCount}
									aria-label={markAsReadLabel}
									title={markAsReadLabel}
									onClick={() => onMarkRead(conversation.cid)}
									className="absolute bottom-2.5 right-2 min-w-4 rounded-[5px] bg-(--accent) px-1 text-center text-[10px] font-medium text-(--accent-foreground) outline-none [font-variant-numeric:tabular-nums] hover:bg-(--accent-hover) focus-visible:shadow-[0_0_0_2px_var(--accent-soft)]"
								>
									{conversation.unreadCount}
								</button>
							)}
						</div>
					);
				})
			)}
		</div>
	</aside>
);
