import { cn } from "@/lib/utils";

/**
 * The small loading mark, for lines of text and buttons: a crosshair whose lines
 * open and close like firing spread (`.loading-mark` in index.css). Like the logo
 * below it is never faded in, because WebView2 pauses animations in an unfocused
 * window and would leave it invisible; paused or with reduced motion it is still.
 */
export const LoadingMark = ({ className }: { className?: string }) => (
	<svg
		viewBox="0 0 24 24"
		aria-hidden="true"
		fill="none"
		stroke="currentColor"
		strokeWidth="2.5"
		strokeLinecap="round"
		className={cn("loading-mark size-3.5 shrink-0 overflow-visible text-(--accent-selected)", className)}
	>
		<path data-line="up" d="M12 3.5v4" />
		<path data-line="right" d="M20.5 12h-4" />
		<path data-line="down" d="M12 20.5v-4" />
		<path data-line="left" d="M3.5 12h4" />
		<circle cx="12" cy="12" r="1.5" fill="currentColor" stroke="none" />
	</svg>
);

/**
 * The ValoUtils logo with its wrench turning, as if tightening a bolt
 * (`.loading-logo` in index.css). Redrawn from icon.png in its 512 px space; the
 * startup screen in index.html has the same shapes. Too detailed below ~24 px.
 */
export const LoadingLogo = ({ className }: { className?: string }) => (
	<svg viewBox="78 92 438 438" aria-hidden="true" className={cn("loading-logo size-14 shrink-0 overflow-visible", className)}>
		<path
			d="M90 120v133l111 139h109z M423 120v133l-37 45H280z"
			fill="#ff4655"
			stroke="#ff4655"
			strokeWidth="4"
			strokeLinejoin="round"
		/>
		<path
			data-wrench=""
			d="M335 272A62 62 0 0 1 394 355L497 454A30 30 0 0 1 455 497L357 392A62 62 0 0 1 273 332Q274 319 284 325L313 354L347 344L356 311L327 283Q321 273 335 272ZM476 464a11 11 0 1 0 0 22a11 11 0 1 0 0-22Z"
			fill="#fff"
			fillRule="evenodd"
		/>
	</svg>
);

/** A page or large panel that has nothing to show yet: the logo, its label and the startup screen's bar. */
export const PageLoading = ({ label, className }: { label: string; className?: string }) => (
	<div
		role="status"
		data-loading=""
		className={cn("flex flex-1 flex-col items-center justify-center gap-3 py-10 text-[12px] text-(--text-muted)", className)}
	>
		<LoadingLogo />
		{label}
		{/* Slides without a percentage: how far a request has got isn't known. */}
		<span aria-hidden="true" className="loading-bar mt-1 h-0.5 w-30 overflow-hidden rounded-full bg-white/8 motion-reduce:hidden" />
	</div>
);

/** One line inside a panel that is still loading: the mark beside its label. */
export const InlineLoading = ({ label, className }: { label: string; className?: string }) => (
	<p role="status" data-loading="" className={cn("flex items-center gap-2 text-[11px] text-(--text-muted)", className)}>
		<LoadingMark />
		{label}
	</p>
);
