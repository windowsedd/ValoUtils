import { invoke } from "@tauri-apps/api/core";
import { useState, type RefObject } from "react";
import { useTranslation } from "react-i18next";
import { LuCopy, LuDownload, LuFileCode, LuImage, LuSparkles, LuX } from "react-icons/lu";
import { Button } from "@/components/ui/button";
import { Popover, PopoverContent, PopoverTrigger } from "@/components/ui/popover";
import { aiLanguage, useAiConfigured, type AiReply } from "@/util/ai";
import { reportIpcError } from "@/util/ipc";
import { toast } from "@/util/toast";
import { blobToBase64, HIDE_NAMES, renderChatHtml, renderChatImage, type ExportPlayer, type HideNames } from "./chat-export";

const HIDE_NAMES_KEY = "valoutils.chat.export-hide";

type SummaryEntry = { open: boolean; pending: boolean; text?: string; error?: string };

/** AI summaries of saved chats by `key` (match and room), kept while Chat is open. */
export const useChatSummary = (key: string, transcript: () => string) => {
	const { t, i18n } = useTranslation();
	const [entries, setEntries] = useState<Record<string, SummaryEntry>>({});
	const entry = entries[key];
	const run = async () => {
		if (entry?.pending) return;
		const put = (next: SummaryEntry) => setEntries((current) => ({ ...current, [key]: next }));
		put({ open: true, pending: true, text: entry?.text });
		invoke("analytics_track", { args: ["ai:chat_summary"] }).catch(reportIpcError);
		try {
			const reply = await invoke<AiReply>("ai_chat_summarize", { args: [transcript(), aiLanguage(i18n.language)] });
			if (reply.success && reply.text) put({ open: true, pending: false, text: reply.text });
			else
				put({
					open: true,
					pending: false,
					text: entry?.text,
					error: t(`ai.errors.${reply.code}`, { defaultValue: t("ai.errors.unavailable") }),
				});
		} catch {
			put({ open: true, pending: false, text: entry?.text, error: t("ai.errors.unavailable") });
		}
	};
	const setOpen = (open: boolean) =>
		setEntries((current) => (current[key] ? { ...current, [key]: { ...current[key], open } } : current));
	return {
		entry,
		run,
		close: () => setOpen(false),
		/** The button: hides or shows a summary already made, else asks for one. */
		toggle: () => (entry && (entry.text || entry.pending) ? setOpen(!entry.open) : void run()),
	};
};

export type ChatSummary = ReturnType<typeof useChatSummary>;

/** AI summary and Export, at the right of the saved match's tabs. */
export const SavedChatTools = ({
	source,
	fileName,
	players,
	summary,
	disabled,
}: {
	/** Element holding the match card and the chat thread. */
	source: RefObject<HTMLElement | null>;
	/** Without an extension. */
	fileName: string;
	/** Names to take out of message text when names are hidden. */
	players: readonly ExportPlayer[];
	summary: ChatSummary;
	/** Nothing said in this room. */
	disabled: boolean;
}) => {
	const { t, i18n } = useTranslation();
	const aiConfigured = useAiConfigured();
	const [open, setOpen] = useState(false);
	const [hideNames, setHideNames] = useState<HideNames>(
		() => HIDE_NAMES.find((mode) => mode === localStorage.getItem(HIDE_NAMES_KEY)) ?? "none",
	);
	const hideLabels: Record<HideNames, string> = {
		none: t("chat.exportHideNone"),
		party: t("chat.exportHideParty"),
		all: t("chat.exportHideAll"),
	};
	const [busy, setBusy] = useState<"copy" | "save" | "html" | null>(null);

	const exportChat = async (kind: "copy" | "save" | "html") => {
		const chat = source.current;
		if (!chat) return;
		const options = { hideNames, hiddenName: t("chat.exportHiddenName"), players };
		setBusy(kind);
		invoke("analytics_track", { args: ["chat:history-export", JSON.stringify({ kind, hideNames })] }).catch(reportIpcError);
		try {
			if (kind === "copy") {
				// The promise goes in as is, so the click still counts as the user's when drawing takes a while.
				await navigator.clipboard.write([new ClipboardItem({ "image/png": renderChatImage(chat, options) })]);
				toast.success(t("chat.exportCopied"));
			} else {
				const html = kind === "html";
				const data = html
					? await renderChatHtml(chat, { ...options, title: fileName, language: i18n.language })
					: await blobToBase64(await renderChatImage(chat, options));
				const reply = await invoke<{ success: boolean; canceled?: boolean; filePath?: string; error?: string }>(html ? "save_html" : "save_png", {
					args: [`${fileName}.${html ? "html" : "png"}`, data],
				});
				if (reply.canceled) return;
				if (!reply.success) throw new Error(reply.error);
				toast.success(t(html ? "chat.exportHtmlSaved" : "chat.exportSaved"), { description: reply.filePath });
			}
			setOpen(false);
		} catch (error) {
			toast.error(t("chat.exportFailed"), { description: error instanceof Error ? error.message : undefined });
		} finally {
			setBusy(null);
		}
	};

	return (
		<div className="flex shrink-0 items-center gap-1.5">
			<span title={aiConfigured ? undefined : t("ai.configureHint")}>
				<Button
					size="sm"
					variant="secondary"
					data-chat-summary=""
					disabled={!aiConfigured || disabled}
					aria-expanded={summary.entry?.open ?? false}
					onClick={summary.toggle}
				>
					<LuSparkles />
					{t("chat.aiSummary")}
				</Button>
			</span>
			<Popover open={open} onOpenChange={setOpen}>
				<PopoverTrigger asChild>
					<Button size="sm" variant="secondary" data-chat-export="" disabled={disabled}>
						<LuImage />
						{t("chat.export")}
					</Button>
				</PopoverTrigger>
				<PopoverContent align="end" className="w-64 p-3">
					<p className="text-[11px] leading-4 text-(--text-muted)">{t("chat.exportHint")}</p>
					<p className="mb-1.5 mt-3 text-[12px]">{t("chat.exportHideNames")}</p>
					<div role="radiogroup" aria-label={t("chat.exportHideNames")} className="grid grid-cols-3 gap-0.5 rounded-[7px] bg-(--control) p-0.5">
						{HIDE_NAMES.map((mode) => (
							<button
								key={mode}
								type="button"
								role="radio"
								aria-checked={hideNames === mode}
								data-hide-names={mode}
								onClick={() => {
									setHideNames(mode);
									localStorage.setItem(HIDE_NAMES_KEY, mode);
								}}
								className={`h-6 rounded-[5px] px-1 text-[11px] font-medium outline-none transition-colors focus-visible:shadow-[0_0_0_2px_var(--accent-soft)] ${
									hideNames === mode
										? "bg-(--accent) text-(--accent-foreground)"
										: "text-(--text-secondary) hover:text-(--text-primary)"
								}`}
							>
								{hideLabels[mode]}
							</button>
						))}
					</div>
					{hideNames !== "none" && (
						<p className="mt-1.5 text-[11px] leading-4 text-(--text-muted)">
							{t(hideNames === "party" ? "chat.exportHidePartyHint" : "chat.exportHideAllHint")}
						</p>
					)}
					<div className="mt-3 grid grid-cols-2 gap-1.5">
						<Button size="sm" variant="secondary" disabled={busy !== null} pending={busy === "copy"} onClick={() => void exportChat("copy")}>
							{busy !== "copy" && <LuCopy />}
							{t("chat.exportCopy")}
						</Button>
						<Button size="sm" variant="accent" disabled={busy !== null} pending={busy === "save"} onClick={() => void exportChat("save")}>
							{busy !== "save" && <LuDownload />}
							{t("chat.exportSave")}
						</Button>
						<Button
							size="sm"
							variant="secondary"
							className="col-span-2"
							data-export-html=""
							disabled={busy !== null}
							pending={busy === "html"}
							onClick={() => void exportChat("html")}
						>
							{busy !== "html" && <LuFileCode />}
							{t("chat.exportHtml")}
						</Button>
					</div>
				</PopoverContent>
			</Popover>
		</div>
	);
};

/** The AI summary above the saved lines. */
export const ChatSummaryCard = ({ summary }: { summary: ChatSummary }) => {
	const { t } = useTranslation();
	const { entry } = summary;
	if (!entry?.open) return null;
	return (
		<section
			aria-label={t("chat.aiSummary")}
			aria-busy={entry.pending}
			className="mt-2 flex max-h-[60%] shrink-0 flex-col rounded-[8px] border border-(--border) bg-(--control)/50"
		>
			<header className="flex shrink-0 items-center gap-2 px-3 pt-2 text-[11px] font-medium text-(--text-secondary)">
				<LuSparkles className="size-3.5 text-(--accent-selected)" />
				<span className="flex-1">{t("chat.aiSummary")}</span>
				{!entry.pending && (
					<button type="button" onClick={() => void summary.run()} className="rounded-[5px] px-1.5 py-0.5 outline-none hover:bg-(--surface-hover) hover:text-(--text-primary) focus-visible:shadow-[0_0_0_2px_var(--accent-soft)]">
						{t(entry.text ? "ai.regenerate" : "chat.aiRetry")}
					</button>
				)}
				<button type="button" onClick={summary.close} aria-label={t("chat.aiSummaryClose")} className="grid size-5 place-items-center rounded-[5px] outline-none hover:bg-(--surface-hover) hover:text-(--text-primary) focus-visible:shadow-[0_0_0_2px_var(--accent-soft)]">
					<LuX className="size-3.5" />
				</button>
			</header>
			<div aria-live="polite" className="min-h-0 overflow-y-auto px-3 pb-3 pt-1.5 text-[12px] leading-5">
				{entry.pending && <p className="animate-pulse text-(--text-muted)">{t("chat.aiSummaryPending")}</p>}
				{entry.error && <p role="alert" className="text-(--signal-neg)">{entry.error}</p>}
				{entry.text && !entry.pending && (
					<p className="select-text whitespace-pre-wrap wrap-anywhere text-(--text-primary)">{entry.text}</p>
				)}
			</div>
		</section>
	);
};
