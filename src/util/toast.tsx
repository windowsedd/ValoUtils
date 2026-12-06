import { Toaster, toast } from "sonner";

/**
 * The app's toasts: plain Sonner, styled with the app's own tokens.
 *
 * goey-toast (a "gooey" skin over Sonner) stacked several toasts on top of
 * each other at different widths, stamped each with a time, coloured the
 * title text and morphed a toast with a description into a two-part blob.
 * Here every toast is the same card: a coloured icon, white title, muted
 * description. Up to three stay spread out in the bottom-right corner, clear
 * of the About page's buttons.
 */
export { toast };

export const AppToaster = () => (
	<Toaster
		position="bottom-right"
		theme="dark"
		expand
		visibleToasts={3}
		gap={8}
		offset={16}
		closeButton
		toastOptions={{
			unstyled: true,
			classNames: {
				toast:
					"group relative flex w-[340px] items-start gap-2.5 rounded-[10px] border border-(--border) bg-(--surface) px-3.5 py-3 pr-9 text-[12px] text-(--text-primary) shadow-[0_12px_32px_rgba(0,0,0,0.35)]",
				icon: "mt-px flex size-4 shrink-0 items-center justify-center [&>svg]:size-4",
				content: "flex min-w-0 flex-1 flex-col gap-0.5",
				title: "font-medium leading-snug break-words",
				description: "text-[11px] leading-4 text-(--text-muted)",
				closeButton:
					"absolute right-2 top-2 grid size-5 place-items-center rounded-[5px] text-(--text-muted) opacity-0 transition-opacity hover:bg-(--surface-hover) hover:text-(--text-primary) group-hover:opacity-100 focus-visible:opacity-100 [&>svg]:size-3",
				success: "[&_[data-icon]]:text-(--signal-pos)",
				error: "border-(--signal-neg)/40 [&_[data-icon]]:text-(--signal-neg)",
				info: "[&_[data-icon]]:text-(--accent-selected)",
				warning: "[&_[data-icon]]:text-(--signal-warn)",
			},
		}}
	/>
);
