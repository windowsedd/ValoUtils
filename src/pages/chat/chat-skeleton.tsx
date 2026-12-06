/**
 * Placeholder shapes shown while Chat's first summary (or a thread's history)
 * loads, so the page keeps its layout instead of flashing "Loading…" and then
 * jumping. They pulse unless the viewer asked for reduced motion, and screen
 * readers hear the one `label` instead of empty boxes.
 */
const bar = "rounded-[4px] bg-(--control) animate-pulse motion-reduce:animate-none";

/** Fixed widths, so the shapes don't change size between renders. */
const LINE_WIDTHS = ["w-[55%]", "w-[72%]", "w-[40%]", "w-[64%]", "w-[48%]", "w-[60%]"];

/** Message bubbles: other people's on the left, a few of yours on the right. */
export const ChatMessagesSkeleton = ({ label, rows = 6 }: { label: string; rows?: number }) => (
	<div role="status" aria-label={label} data-chat-skeleton="" className="flex flex-col gap-4 px-4 py-4">
		{Array.from({ length: rows }, (_, index) => {
			const mine = index % 3 === 2;
			return (
				<div key={index} aria-hidden="true" className={`flex items-end gap-2.5 ${mine ? "flex-row-reverse" : ""}`}>
					{!mine && <span className={`size-7 shrink-0 rounded-full ${bar}`} />}
					<div className={`flex min-w-0 flex-1 flex-col gap-1.5 ${mine ? "items-end" : ""}`}>
						{!mine && <span className={`h-2.5 w-20 max-w-[40%] ${bar}`} />}
						<span className={`h-8 max-w-60 rounded-[10px] ${LINE_WIDTHS[index % LINE_WIDTHS.length]} ${bar}`} />
					</div>
				</div>
			);
		})}
	</div>
);

/** The whole thread while Chat first loads: a header strip, bubbles and the composer. */
export const ChatThreadSkeleton = ({ label }: { label: string }) => (
	<div className="flex min-h-0 flex-1 flex-col">
		<div aria-hidden="true" className="flex shrink-0 items-center gap-2.5 border-b border-(--border) px-3 py-2.5">
			<span className={`size-7.5 rounded-[6px] ${bar}`} />
			<div className="flex flex-col gap-1.5">
				<span className={`h-3 w-28 ${bar}`} />
				<span className={`h-2.5 w-16 ${bar}`} />
			</div>
		</div>
		<div className="min-h-0 flex-1 overflow-hidden">
			<ChatMessagesSkeleton label={label} />
		</div>
		<div aria-hidden="true" className="shrink-0 border-t border-(--border) p-2">
			<span className={`block h-9 w-full rounded-[8px] ${bar}`} />
		</div>
	</div>
);

/** Rows for the side lists (conversations, friends): avatar, name, status. */
export const ChatListSkeleton = ({ label, rows = 6 }: { label: string; rows?: number }) => (
	<div role="status" aria-label={label} data-chat-skeleton="" className="flex flex-col gap-1 px-1.5 py-1">
		{Array.from({ length: rows }, (_, index) => (
			<div key={index} aria-hidden="true" className="flex items-center gap-2.5 px-2 py-2">
				<span className={`size-8 shrink-0 rounded-[6px] ${bar}`} />
				<div className="flex min-w-0 flex-1 flex-col gap-1.5">
					<span className={`h-3 ${index % 2 ? "w-24" : "w-32"} ${bar}`} />
					<span className={`h-2.5 ${index % 3 ? "w-16" : "w-20"} ${bar}`} />
				</div>
			</div>
		))}
	</div>
);
