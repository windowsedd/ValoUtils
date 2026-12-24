import { invoke } from "@tauri-apps/api/core";
import { useEffect, useMemo, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import type { ChatMessage } from "@/types/chat";
import { reportIpcError } from "@/util/ipc";
import { toast } from "@/util/toast";
import { chunked, TRANSLATE_CHUNK, translatableBodies, translationsByMessage } from "./chat-translation";

type LinesReply = { success: true; translations: (string | null)[] } | { success: false; error?: string };

/**
 * Translates every line of the saved chat `key` with the translator from
 * Settings. Lines already translated are kept while Chat is open, so showing
 * them again or retrying after a failure only asks for what is missing.
 */
export const useChatTranslation = (key: string, messages: readonly ChatMessage[]) => {
	const { t } = useTranslation();
	const [byBody, setByBody] = useState<ReadonlyMap<string, string>>(new Map());
	const [shown, setShown] = useState<ReadonlySet<string>>(new Set());
	const [progress, setProgress] = useState<{ key: string; done: number; total: number } | null>(null);
	const active = useRef(true);
	useEffect(() => {
		active.current = true;
		return () => {
			active.current = false;
		};
	}, []);

	const isShown = shown.has(key);
	const show = (value: boolean) =>
		setShown((current) => {
			const next = new Set(current);
			if (value) next.add(key);
			else next.delete(key);
			return next;
		});

	const run = async () => {
		const missing = translatableBodies(messages).filter((body) => !byBody.has(body));
		show(true);
		if (missing.length === 0) return;
		invoke("analytics_track", { args: ["chat:history-translate", JSON.stringify({ lines: missing.length })] }).catch(reportIpcError);
		let done = 0;
		let failed = 0;
		setProgress({ key, done, total: missing.length });
		for (const lines of chunked(missing, TRANSLATE_CHUNK)) {
			let reply: LinesReply;
			try {
				reply = await invoke<LinesReply>("chat_translate_lines", { args: [lines] });
			} catch (error) {
				reply = { success: false, error: String(error) };
			}
			if (!active.current) return;
			if (!reply.success) {
				toast.error(t("chat.translateChatFailed"), { description: reply.error });
				// Nothing to show yet: the button goes back to Translate chat.
				if (done === 0 && missing.length === translatableBodies(messages).length) show(false);
				failed = 0;
				break;
			}
			const { translations } = reply;
			failed += lines.filter((_, index) => !translations[index]).length;
			setByBody((current) => {
				const next = new Map(current);
				lines.forEach((line, index) => {
					const translated = translations[index];
					if (translated) next.set(line, translated);
				});
				return next;
			});
			done += lines.length;
			setProgress({ key, done, total: missing.length });
		}
		setProgress(null);
		if (failed > 0) toast.warning(t("chat.translateChatPartial", { count: failed }));
	};

	return {
		translations: useMemo(() => (isShown ? translationsByMessage(messages, byBody) : {}), [isShown, messages, byBody]),
		shown: isShown,
		/** Progress of this chat, or null; `busy` also covers another chat still running. */
		progress: progress?.key === key ? progress : null,
		busy: progress !== null,
		toggle: () => (isShown ? show(false) : void run()),
	};
};

export type ChatTranslation = ReturnType<typeof useChatTranslation>;
