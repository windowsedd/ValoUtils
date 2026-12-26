import { invoke } from "@tauri-apps/api/core";
import { useEffect, useMemo, useRef, useState } from "react";
import type { ChatMessage } from "@/types/chat";
import { reportIpcError } from "@/util/ipc";
import { autoTranslateLines, translationsByMessage } from "./chat-translation";

type LinesReply = { success: true; translations: (string | null)[] } | { success: false; error?: string };

/** Lines that arrive together go out in one request. */
const GATHER_MS = 700;
/** After a refusal: 30 s, then twice as long each time, up to 10 min. */
const retryDelay = (failures: number) => Math.min(30_000 * 2 ** (failures - 1), 600_000);

const TRANSLATOR_KEYS = ["translatorProvider", "translatorSourceLanguage", "translatorTargetLanguage", "deeplApiKey", "aiProvider", "aiProviders"];

/**
 * Translates other players' lines in the open room `messages` as they arrive,
 * with the translator from Settings, while `autoTranslateChat` is on. Each
 * different line is asked for once; after a failure it waits before asking again.
 */
export const useAutoTranslation = (active: boolean, messages: readonly ChatMessage[]) => {
	const [enabled, setEnabledState] = useState(false);
	const [target, setTarget] = useState("en");
	/** Null for a line the translator couldn't do, so it isn't asked for again. */
	const [byBody, setByBody] = useState<ReadonlyMap<string, string | null>>(new Map());
	const [problem, setProblem] = useState<string | null>(null);
	const [visible, setVisible] = useState(() => !document.hidden);
	const failures = useRef(0);
	const running = useRef(false);
	/** Changes with the translator's settings, so an answer to the old ones is dropped. */
	const generation = useRef(0);
	const mounted = useRef(true);

	useEffect(() => {
		mounted.current = true;
		const load = () =>
			invoke<{ autoTranslateChat?: boolean; translatorTargetLanguage?: string }>("config_get_all")
				.then((config) => {
					if (!mounted.current) return;
					setEnabledState(config?.autoTranslateChat === true);
					setTarget(config?.translatorTargetLanguage || "en");
				})
				.catch(reportIpcError);
		void load();
		const onConfig = (event: Event) => {
			const { key, value } = (event as CustomEvent<{ key: string; value: unknown }>).detail ?? {};
			if (key === "autoTranslateChat") setEnabledState(value === true);
			else if (TRANSLATOR_KEYS.includes(key)) {
				generation.current += 1;
				if (key === "translatorTargetLanguage") setTarget(String(value || "en"));
				setByBody(new Map());
			} else return;
			failures.current = 0;
			setProblem(null);
		};
		const onVisibility = () => setVisible(!document.hidden);
		window.addEventListener("valoutils:config-changed", onConfig);
		document.addEventListener("visibilitychange", onVisibility);
		return () => {
			mounted.current = false;
			window.removeEventListener("valoutils:config-changed", onConfig);
			document.removeEventListener("visibilitychange", onVisibility);
		};
	}, []);

	const on = enabled && active;
	useEffect(() => {
		if (problem === null) return;
		const timer = setTimeout(() => setProblem(null), retryDelay(failures.current));
		return () => clearTimeout(timer);
	}, [problem]);

	useEffect(() => {
		if (!on || !visible || problem !== null || running.current) return;
		const lines = autoTranslateLines(messages, byBody, target);
		if (lines.length === 0) return;
		const timer = setTimeout(async () => {
			running.current = true;
			const asked = generation.current;
			const reply = await invoke<LinesReply>("chat_translate_lines", { args: [lines] }).catch(
				(error): LinesReply => ({ success: false, error: String(error) }),
			);
			running.current = false;
			if (!mounted.current) return;
			if (asked !== generation.current) return setByBody((current) => new Map(current));
			if (!reply.success) {
				failures.current += 1;
				return setProblem(reply.error ?? "");
			}
			failures.current = 0;
			setByBody((current) => {
				const next = new Map(current);
				lines.forEach((line, index) => next.set(line, reply.translations[index] ?? null));
				return next;
			});
		}, GATHER_MS);
		return () => clearTimeout(timer);
	}, [on, visible, problem, messages, byBody, target]);

	return {
		enabled,
		/** Why translating is paused, or null. */
		problem: on ? problem : null,
		translations: useMemo(() => (on ? translationsByMessage(messages.filter((message) => !message.isSelf), byBody) : {}), [on, messages, byBody]),
		setEnabled: (value: boolean) => {
			invoke("config_set", { args: ["autoTranslateChat", value] }).catch(reportIpcError);
			window.dispatchEvent(new CustomEvent("valoutils:config-changed", { detail: { key: "autoTranslateChat", value } }));
			invoke("analytics_track", { args: ["chat:auto-translate", JSON.stringify({ enabled: value })] }).catch(reportIpcError);
		},
	};
};
