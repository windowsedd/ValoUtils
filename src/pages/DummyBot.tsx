import { reportIpcError } from "@/util/ipc";
import { useAiConfigured } from "@/util/ai";
import { SelectMenu } from "@/components/select-menu";
import { ClientConfigWakeButton } from "@/components/client-config-wake-button";
import { Switch } from "@/components/ui/switch";
import { invoke } from "@tauri-apps/api/core";
import { PageHeader, PageTabs, SectionCard, SectionRow, pageBodyClass } from "@/components/section-card";
import { TabPanelContent } from "@/util/motion";
import { useCallback, useEffect, useRef, useState, type ReactNode } from "react";
import { useTranslation } from "react-i18next";
import {
	LuActivity,
	LuBookOpen,
	LuBot,
	LuCheck,
	LuChevronDown,
	LuCopy,
	LuFolderOpen,
	LuMessagesSquare,
	LuPencil,
	LuPlay,
	LuPlus,
	LuRadioTower,
	LuSparkles,
	LuTerminal,
	LuTrash2,
	LuX,
} from "react-icons/lu";
import {
	CUSTOM_BOT_COMMAND_PRESETS,
	CUSTOM_COMMAND_QUEUE_SCOPES,
	CUSTOM_COMMAND_WHENS,
	MAX_LIFECYCLE_COMMANDS_PER_EVENT,
	RESERVED_CUSTOM_TRIGGERS,
	canonicalCustomTrigger,
	channelsForCustomCommand,
	customPresetConflicts,
	isLifecycleWhen,
	lifecycleRuleError,
	normalizeCustomBotCommand,
	normalizeCustomBotCommands,
	starterPackAdditions,
	type CustomBotCommand,
	type CustomBotCommandPreset,
	type CustomCommandWhen,
} from "./bot-custom-command";
import { BotCommandMessageEditor } from "./bot-command-message-editor";
import { BotLanguageCombobox } from "./bot-language-combobox";
import { useDummyBotChat } from "./chat/use-dummy-bot-chat";
import { useChatCommandHints } from "./chat/command-hints";
import { ChatComposer } from "./chat/chat-composer";
import { shouldStickToBottom } from "./chat/chat-model";
import type { TranslationProvider } from "@/util/translation-languages";

type FakePlayerState = {
	success: boolean;
	displayName: string;
	presence: { enabled: boolean; mode: string; connectToMuc: boolean; activeConnections: number };
};
type LaunchState = {
	success: boolean; running: boolean; url: string; riotClientRunning: boolean;
	relayRunning: boolean; relayPort: number | null; activeConnections: number;
	upstreamReady: boolean; presenceMode: string; lastWarning: string | null;
};
type DiagnosticCheck = {
	id: "configServer" | "relayServer" | "riotClient" | "upstreamDns" | "upstreamReach" | string;
	status: "ok" | "warn" | "fail";
	detail: string;
};
type RelayDiagnosticResult = {
	success: boolean;
	checks: DiagnosticCheck[];
	lastWarning: string | null;
	report: string;
	error?: string;
};

const BOT_TABS = ["commands", "relay", "conversation", "reference"] as const;
type BotTab = (typeof BOT_TABS)[number];
const TAB_STORAGE_KEY = "valoutils.bot.tab";
const LIFECYCLE_WHENS = CUSTOM_COMMAND_WHENS.filter((when) => isLifecycleWhen(when));

/** The last tab is a per-viewer convenience; storage may be unavailable. */
const readStoredTab = (): BotTab => {
	try {
		const stored = localStorage.getItem(TAB_STORAGE_KEY);
		return BOT_TABS.includes(stored as BotTab) ? (stored as BotTab) : "commands";
	} catch {
		return "commands";
	}
};

/** A two-way switch like the Rage reply switch: one saved config value. */
function ChoiceSwitch<T extends string>({
	label,
	value,
	options,
	onChange,
}: {
	label: string;
	value: T | null;
	options: { value: T; label: string; ai?: boolean }[];
	onChange: (value: T) => void;
}) {
	return (
		<div role="radiogroup" aria-label={label} className="grid grid-cols-2 gap-0.5 rounded-[8px] border border-(--border) bg-(--control) p-0.5">
			{options.map((option) => (
				<button
					key={option.value}
					type="button"
					role="radio"
					aria-checked={value === option.value}
					disabled={value === null}
					onClick={() => onChange(option.value)}
					className={`flex h-7 items-center justify-center gap-1.5 rounded-[6px] text-[11px] font-medium transition-colors ${
						value === option.value
							? "bg-(--surface) text-(--text-primary) shadow-[0_1px_2px_rgba(0,0,0,0.25)]"
							: "text-(--text-muted) hover:text-(--text-secondary)"
					}`}
				>
					{option.ai && <LuSparkles className="h-3 w-3 text-(--accent-selected)" aria-hidden="true" />}
					{option.label}
				</button>
			))}
		</div>
	);
}

const fieldClass =
	"min-w-0 w-full rounded-[6px] border border-(--border) bg-(--control) px-2 py-1.5 text-[12px] text-(--text-primary) outline-none focus-visible:border-(--accent) focus-visible:shadow-[0_0_0_2px_var(--accent-soft)]";
const secondaryButton =
	"flex h-8 items-center justify-center gap-1.5 rounded-[6px] border border-(--border) bg-(--control) px-3 text-[12px] font-medium text-(--text-primary) transition-colors hover:bg-(--surface-hover) disabled:cursor-not-allowed disabled:opacity-40";
const primaryButton =
	"flex h-8 items-center justify-center gap-1.5 rounded-[6px] border border-(--accent-border) bg-(--accent-soft) px-3 text-[12px] font-medium text-(--accent-selected) transition-colors hover:bg-(--accent-soft-hover) disabled:cursor-not-allowed disabled:opacity-40";
const iconButton =
	"grid h-7 w-7 shrink-0 place-items-center rounded-[6px] text-(--text-muted) transition-colors hover:bg-(--surface-hover)";

/** Labelled wrapper so each builder control says what it sets. */
const Field = ({
	label,
	className = "",
	children,
}: {
	label: string;
	className?: string;
	children: ReactNode;
}) => (
	<label className={`flex min-w-0 flex-col gap-1 ${className}`}>
		<span className="text-[11px] font-medium text-(--text-secondary)">{label}</span>
		{children}
	</label>
);

/** Small label inside a card that splits it into named groups. */
const GroupLabel = ({ children, right }: { children: ReactNode; right?: ReactNode }) => (
	<div className="flex items-center justify-between gap-2 px-3 pt-2 pb-1">
		<span className="text-[11px] font-medium text-(--text-muted)">{children}</span>
		{right}
	</div>
);

/** One built-in command in the reference: syntax, what it does, an example. */
const ReferenceItem = ({ syntax, desc, example }: { syntax: string; desc: string; example?: string }) => (
	<div className="rounded-[8px] px-3 py-2.5 transition-colors hover:bg-(--surface-hover)">
		<p className="font-mono text-[12px] text-(--accent-selected)">{syntax}</p>
		<p className="mt-1 text-[11px] leading-5 text-(--text-secondary)">{desc}</p>
		{example && (
			<p className="mt-1.5 inline-block rounded-[5px] bg-(--control) px-1.5 py-0.5 font-mono text-[11px] text-(--text-muted)">
				{example}
			</p>
		)}
	</div>
);

const statusTone = (status: DiagnosticCheck["status"]) =>
	status === "ok"
		? { dot: "bg-(--signal-pos)", text: "text-(--signal-pos)" }
		: status === "warn"
			? { dot: "bg-(--signal-warn)", text: "text-(--signal-warn)" }
			: { dot: "bg-(--signal-neg)", text: "text-(--signal-neg)" };

/**
 * The Bot conversation with a composer: lines run exactly as a whisper to the
 * bot would, so commands (built-in and custom) can be tried without the game.
 */
const ConversationPanel = ({ botName }: { botName: string }) => {
	const { t } = useTranslation();
	const { messages, draft, setDraft, sending, error, send } = useDummyBotChat(true, botName);
	const commands = useChatCommandHints();
	const transcriptRef = useRef<HTMLDivElement>(null);
	/** Follows new lines only while the reader is at the bottom, like Chat. */
	const stickRef = useRef(true);
	const lastMessage = messages[messages.length - 1];

	// Keyed on the newest line, not the count: the transcript is capped, so the
	// count stops moving, and reading older lines must not be yanked down.
	useEffect(() => {
		const node = transcriptRef.current;
		if (node && (stickRef.current || lastMessage?.isSelf)) node.scrollTop = node.scrollHeight;
	}, [lastMessage?.id, lastMessage?.isSelf]);

	return (
		<div className="flex min-h-0 flex-1 flex-col px-6 pt-5 pb-6">
			<section className="flex min-h-0 flex-1 flex-col rounded-[12px] border border-(--border) bg-(--surface)">
				<header className="flex items-center justify-between gap-3 border-b border-(--line) px-4 py-2.5">
					<div className="min-w-0">
						<h2 className="truncate text-[12px] font-semibold text-(--text-primary)">{botName}</h2>
						<p className="truncate text-[11px] text-(--text-muted)">{t("dummyBot.conversationHint")}</p>
					</div>
					<span className="shrink-0 text-[11px] tabular-nums text-(--text-muted)">{messages.length}</span>
				</header>
				<div
					ref={transcriptRef}
					role="log"
					onScroll={() => {
						const node = transcriptRef.current;
						if (node) stickRef.current = shouldStickToBottom(node, false);
					}}
					className="flex min-h-0 flex-1 flex-col gap-1.5 overflow-y-auto [overflow-anchor:none] px-4 py-3"
				>
					{messages.length === 0 && (
						<div className="m-auto flex max-w-xs flex-col items-center gap-2 text-center">
							<LuMessagesSquare className="h-5 w-5 text-(--text-muted)" aria-hidden="true" />
							<p className="text-[12px] text-(--text-secondary)">{t("dummyBot.empty")}</p>
							<p className="text-[11px] leading-4 text-(--text-muted)">{t("dummyBot.conversationEmptyHint")}</p>
						</div>
					)}
					{messages.map((message) => (
						<div
							key={message.id}
							className={`max-w-[80%] rounded-[10px] px-3 py-2 text-[12px] ${
								message.isSelf
									? "self-end rounded-br-[4px] bg-(--accent-soft) text-(--accent-selected)"
									: "self-start rounded-bl-[4px] bg-(--control) text-(--text-primary)"
							}`}
						>
							<p className="whitespace-pre-wrap break-words">{message.body}</p>
						</div>
					))}
				</div>
				{/* The Chat composer: typing . or / suggests the commands, /rage included. */}
				<ChatComposer
					draft={draft}
					disabled={false}
					disabledReason=""
					sending={sending}
					sendError={error}
					placeholder={t("dummyBot.composerPlaceholder")}
					sendLabel={t("dummyBot.composerSend")}
					sendingLabel={t("chat.sending")}
					commands={commands}
					hint={t("dummyBot.composerHint")}
					onDraftChange={setDraft}
					onSend={send}
				/>
			</section>
		</div>
	);
};

const DummyBot = () => {
	const { t } = useTranslation();
	const channelLabel = (channel: string) => (channel === "direct" ? t("dummyBot.customTargetDirect") : channel);
	const channelOptions = (action: CustomBotCommand["action"]) =>
		channelsForCustomCommand(action).map((channel) => ({ value: channel, label: channelLabel(channel) }));
	const [tab, setTabState] = useState<BotTab>(readStoredTab);
	const [state, setState] = useState<FakePlayerState | null>(null);
	const [launch, setLaunch] = useState<LaunchState | null>(null);
	const [launchError, setLaunchError] = useState<string | null>(null);
	const [launchBusy, setLaunchBusy] = useState(false);
	const [diagBusy, setDiagBusy] = useState(false);
	const [diagResult, setDiagResult] = useState<RelayDiagnosticResult | null>(null);
	const [diagError, setDiagError] = useState<string | null>(null);
	const [diagCopied, setDiagCopied] = useState(false);
	const [customCommands, setCustomCommands] = useState<CustomBotCommand[]>([]);
	const [draft, setDraft] = useState<CustomBotCommand>({
		when: "command",
		enabled: true,
		queueScope: "all",
		trigger: "",
		action: "send",
		channel: "team",
		language: "zh_tw",
		message: "",
		count: 1,
	});
	const [customError, setCustomError] = useState<string | null>(null);
	/** Index being edited, or null while composing a new command. */
	const [editingIndex, setEditingIndex] = useState<number | null>(null);
	/** Null follows empty-state auto-open; explicit boolean respects user toggle. */
	const [presetsOpen, setPresetsOpen] = useState<boolean | null>(null);
	/** Drives the language list; the bot translates through whichever provider Settings picked. */
	const [provider, setProvider] = useState<TranslationProvider>("google");
	/** `/rage` reply text (`rageReply`); null until config has loaded. */
	const [rageReply, setRageReply] = useState<string | null>(null);
	/** Who writes the `/rage` reply: your fixed text, or the AI provider from a prompt. */
	const [rageMode, setRageMode] = useState<"fixed" | "ai" | null>(null);
	const [rageAiPrompt, setRageAiPrompt] = useState<string | null>(null);
	/** `/rage` style: roast them with their K/D, or the calm reply below. */
	const [rageStyle, setRageStyle] = useState<"roast" | "calm" | null>(null);
	/** Who writes roasts (`/bs`, `/rage` in Roast style): the built-in generator or the AI provider. */
	const [roastMode, setRoastMode] = useState<"generator" | "ai" | null>(null);
	/** Your own roast lines, `||`-separated, mixed into the generator. */
	const [roastLines, setRoastLines] = useState<string | null>(null);
	const [roastAiPrompt, setRoastAiPrompt] = useState<string | null>(null);
	const aiConfigured = useAiConfigured();
	const editorRef = useRef<HTMLElement>(null);
	const triggerRef = useRef<HTMLInputElement>(null);

	const setTab = (next: BotTab) => {
		setTabState(next);
		try {
			localStorage.setItem(TAB_STORAGE_KEY, next);
		} catch {
			/* storage unavailable: the tab just isn't remembered */
		}
	};

	const launched = useCallback((message: any) => {
		setLaunchBusy(false);
		try {
			const result = message;
			setLaunchError(result.success ? null : result.error);
			if (result.success && result.configUrl) {
				setLaunch(current => current ? { ...current, running: true, url: result.configUrl } : current);
			}
		}
		catch { setLaunchError(t("dummyBot.launchFailed")); }
	}, [t]);

	useEffect(() => {
		const applyConfig = (message: any) => {
			try {
				const config = message as {
					botCustomCommands?: unknown;
					translatorProvider?: unknown;
					rageReply?: unknown;
					rageReplyMode?: unknown;
					rageAiPrompt?: unknown;
					rageStyle?: unknown;
					roastMode?: unknown;
					roastLines?: unknown;
					roastAiPrompt?: unknown;
				};
				setCustomCommands(normalizeCustomBotCommands(config.botCustomCommands));
				// Read once: later polls must not overwrite what is being typed.
				setRageReply((current) => current ?? (typeof config.rageReply === "string" ? config.rageReply : ""));
				setRageAiPrompt((current) => current ?? (typeof config.rageAiPrompt === "string" ? config.rageAiPrompt : ""));
				setRageMode((current) => current ?? (config.rageReplyMode === "ai" ? "ai" : "fixed"));
				setRageStyle((current) => current ?? (config.rageStyle === "calm" ? "calm" : "roast"));
				setRoastMode((current) => current ?? (config.roastMode === "ai" ? "ai" : "generator"));
				setRoastLines((current) => current ?? (typeof config.roastLines === "string" ? config.roastLines : ""));
				setRoastAiPrompt((current) => current ?? (typeof config.roastAiPrompt === "string" ? config.roastAiPrompt : ""));
				setProvider(config.translatorProvider === "deepl" || config.translatorProvider === "ai" ? config.translatorProvider : "google");
			} catch { /* ignore */ }
		};

		let active = true;
		const poll = () => {
			invoke<any>("fake_player_state")
				.then(reply => { if (active) setState(reply); })
				.catch(error => { if (active) setState({ success: false, error: String(error) } as never); });
			invoke<any>("client_config_status")
				.then(reply => { if (active) setLaunch(reply); })
				.catch(error => { if (active) setLaunch({ success: false, error: String(error) } as never); });
			invoke<any>("config_get_all")
				.then(reply => { if (active) applyConfig(reply); })
				.catch(() => { /* keep the last config */ });
		};
		poll();
		const timer = setInterval(poll, 2000);
		return () => {
			active = false;
			clearInterval(timer);
		};
	}, [t]);

	const saveCustomCommands = (next: CustomBotCommand[]) => {
		const normalized = normalizeCustomBotCommands(next);
		setCustomCommands(normalized);
		invoke("config_set", { args: ["botCustomCommands", normalized] }).catch(reportIpcError);
	};

	const blankDraft: CustomBotCommand = {
		when: "command",
		enabled: true,
		queueScope: "all",
		trigger: "",
		action: "send",
		channel: "team",
		language: draft.language,
		message: "",
		count: 1,
	};

	/**
	 * The draft after switching its event, or an error when that event is full.
	 * A lifecycle event moves to a free target room, since each room fires once.
	 */
	const draftForWhen = (
		when: CustomCommandWhen,
		others: CustomBotCommand[],
		base: CustomBotCommand,
	): CustomBotCommand | string => {
		if (isLifecycleWhen(when)) {
			const sameEvent = others.filter((item) => item.when === when);
			if (sameEvent.length >= MAX_LIFECYCLE_COMMANDS_PER_EVENT) {
				return t("dummyBot.customLifecycleLimit", { max: MAX_LIFECYCLE_COMMANDS_PER_EVENT });
			}
			const usedChannels = new Set(sameEvent.map((item) => item.channel));
			const channel = usedChannels.has(base.channel)
				? channelsForCustomCommand("send").find((item) => !usedChannels.has(item)) ?? base.channel
				: base.channel;
			const queueScope = isLifecycleWhen(base.when) ? base.queueScope : "standard";
			return normalizeCustomBotCommand({ ...base, when, channel, queueScope });
		}
		return normalizeCustomBotCommand({ ...base, when, queueScope: "all", trigger: "", action: "send", channel: "team" });
	};

	const selectWhen = (when: CustomCommandWhen) => {
		const others = customCommands.filter((_, index) => index !== editingIndex);
		const next = draftForWhen(when, others, draft);
		if (typeof next === "string") {
			setCustomError(next);
			return;
		}
		setDraft(next);
		setCustomError(null);
	};

	const focusEditor = () =>
		requestAnimationFrame(() => {
			editorRef.current?.scrollIntoView({ block: "nearest", behavior: "smooth" });
			// Only the trigger: focusing an event's language field would open its list.
			triggerRef.current?.focus();
		});

	/** Opens a blank editor, already set to an event when one is given. */
	const startNew = (when: CustomCommandWhen = "command") => {
		setEditingIndex(null);
		const next = draftForWhen(when, customCommands, normalizeCustomBotCommand(blankDraft));
		if (typeof next === "string") {
			setDraft(normalizeCustomBotCommand(blankDraft));
			setCustomError(next);
		} else {
			setDraft(next);
			setCustomError(null);
		}
		focusEditor();
	};

	const cancelEdit = () => {
		setEditingIndex(null);
		setDraft(normalizeCustomBotCommand(blankDraft));
		setCustomError(null);
	};

	const startEdit = (index: number) => {
		const target = customCommands[index];
		if (!target) return;
		setEditingIndex(index);
		setDraft(normalizeCustomBotCommand({ ...target }));
		setCustomError(null);
		focusEditor();
	};

	const removeCustomCommand = (index: number) => {
		// Indices shift on delete, so an open editor would silently retarget.
		if (editingIndex !== null) setEditingIndex(null);
		setDraft((current) => normalizeCustomBotCommand({ ...current, when: "command", trigger: "", message: "" }));
		setCustomError(null);
		saveCustomCommands(customCommands.filter((_, commandIndex) => commandIndex !== index));
	};

	const toggleCustomCommand = (index: number) => {
		const target = customCommands[index];
		if (!target) return;
		const nextEnabled = !target.enabled;
		saveCustomCommands(
			customCommands.map((item, itemIndex) =>
				itemIndex === index ? { ...item, enabled: nextEnabled } : item,
			),
		);
		if (editingIndex === index) {
			setDraft((current) => ({ ...current, enabled: nextEnabled }));
		}
	};

	const addPresetCommand = (preset: CustomBotCommandPreset) => {
		if (customPresetConflicts(customCommands, preset.command)) return;
		saveCustomCommands([...customCommands, normalizeCustomBotCommand(preset.command)]);
		setCustomError(null);
	};

	const starterAdditions = starterPackAdditions(customCommands);
	const addStarterPack = () => {
		if (starterAdditions.length === 0) return;
		saveCustomCommands([...customCommands, ...starterAdditions]);
		setCustomError(null);
	};

	const submitCustomCommand = () => {
		const lifecycle = isLifecycleWhen(draft.when);
		const trigger = lifecycle ? "" : canonicalCustomTrigger(draft.trigger);
		// The row being edited must not collide with itself.
		const others = customCommands.filter((_, index) => index !== editingIndex);
		if (!lifecycle) {
			if (!trigger) {
				setCustomError(t("dummyBot.customTriggerRequired"));
				return;
			}
			if (RESERVED_CUSTOM_TRIGGERS.has(trigger)) {
				setCustomError(t("dummyBot.customTriggerReserved"));
				return;
			}
			if (others.some((item) => item.when === "command" && canonicalCustomTrigger(item.trigger) === trigger)) {
				setCustomError(t("dummyBot.customTriggerExists"));
				return;
			}
		} else {
			const issue = lifecycleRuleError(others, draft);
			if (issue === "channelConflict") {
				setCustomError(t("dummyBot.customLifecycleChannelExists"));
				return;
			}
			if (issue === "eventLimit") {
				setCustomError(t("dummyBot.customLifecycleLimit", { max: MAX_LIFECYCLE_COMMANDS_PER_EVENT }));
				return;
			}
		}
		if (draft.action === "send" && !draft.message.trim()) {
			setCustomError(t("dummyBot.customMessageRequired"));
			return;
		}
		const entry = normalizeCustomBotCommand({
			...draft,
			trigger,
			language: draft.language.trim() || "none",
			message: draft.message.trim(),
			count: Math.max(1, Number(draft.count) || 1),
		});
		saveCustomCommands(
			editingIndex === null
				? [...customCommands, entry]
				: customCommands.map((item, index) => (index === editingIndex ? entry : item)),
		);
		setEditingIndex(null);
		setDraft(normalizeCustomBotCommand(blankDraft));
		setCustomError(null);
	};

	const runDiagnostics = useCallback(() => {
		setDiagBusy(true);
		setDiagError(null);
		setDiagCopied(false);
		invoke<RelayDiagnosticResult>("relay_diagnose")
			.then((result) => {
				if (result?.success) {
					setDiagResult(result);
				} else {
					setDiagError(result?.error || t("dummyBot.diagnoseFailed"));
				}
			})
			.catch((error) => {
				setDiagError(String(error) || t("dummyBot.diagnoseFailed"));
			})
			.finally(() => {
				setDiagBusy(false);
			});
	}, [t]);

	const copyDiagnosticReport = useCallback(() => {
		if (!diagResult?.report) return;
		invoke("clipboard_set", { args: [diagResult.report] })
			.then(() => {
				setDiagCopied(true);
				setTimeout(() => setDiagCopied(false), 2000);
			})
			.catch(reportIpcError);
	}, [diagResult]);

	const startLaunch = (command: "riot_launch_normal" | "riot_launch_with_config") => {
		setLaunchBusy(true);
		setLaunchError(null);
		invoke<any>(command, { args: ["valorant", "live"] })
			.then(launched)
			.catch(error => launched({ success: false, error: String(error) }));
	};

	const botName = state?.displayName || t("dummyBot.fallbackName");
	/*
	 * Three distinct conditions were collapsed into one "Connected / Waiting"
	 * word: a relay that isn't up at all reads the same as one that is up and
	 * simply has nobody attached yet.
	 */
	const relay = launch?.activeConnections
		? { key: "connected", tone: "text-(--signal-pos)", dot: "bg-(--signal-pos)" }
		: launch?.relayRunning
			? { key: "waiting", tone: "text-(--signal-warn)", dot: "bg-(--signal-warn)" }
			: { key: "relayStopped", tone: "text-(--text-muted)", dot: "bg-(--text-muted)" };
	// Status is null until the first poll lands, so treat unknown as "can't yet".
	const launchDisabled = launchBusy || launch?.riotClientRunning !== false;
	const presenceMode = state?.presence?.enabled
		? t(`dummyBot.mode.${state.presence.mode}`, { defaultValue: state.presence.mode })
		: t("dummyBot.disabled");

	const indexed = customCommands.map((item, index) => ({ item, index }));
	const chatCommands = indexed.filter(({ item }) => !isLifecycleWhen(item.when));
	const eventCommands = indexed.filter(({ item }) => isLifecycleWhen(item.when));
	const draftLifecycle = isLifecycleWhen(draft.when);
	const isPresetsOpen = presetsOpen ?? customCommands.length === 0;

	/** One saved command: click to edit, switch to pause, trash to delete. */
	const commandRow = ({ item, index }: { item: CustomBotCommand; index: number }) => {
		const lifecycle = isLifecycleWhen(item.when);
		const editing = editingIndex === index;
		return (
			<div
				key={`${item.when}:${item.trigger}:${index}`}
				className={`group flex items-center gap-2 rounded-[8px] pr-1.5 transition-colors ${
					editing ? "bg-(--accent-soft)" : "hover:bg-(--surface-hover)"
				}`}
			>
				<button
					type="button"
					onClick={() => startEdit(index)}
					aria-label={t("dummyBot.customEdit")}
					className={`flex min-w-0 flex-1 flex-col gap-1 rounded-[8px] py-2 pl-3 text-left outline-none focus-visible:shadow-[0_0_0_2px_var(--accent-soft)] ${
						item.enabled ? "" : "opacity-50"
					}`}
				>
					<span className="flex min-w-0 items-center gap-1.5">
						<span
							className={`shrink-0 rounded-[5px] border px-1.5 py-0.5 text-[11px] leading-none ${
								lifecycle
									? "border-(--border) bg-(--control) text-(--text-secondary)"
									: "border-(--accent-border) bg-(--accent-soft) font-mono text-(--accent-selected)"
							}`}
						>
							{lifecycle ? channelLabel(item.channel) : item.trigger}
						</span>
						<span className="truncate text-[11px] text-(--text-muted)">
							{/* An event row can only send, and its chip already names the room. */}
							{[
								lifecycle
									? t(`dummyBot.customQueueScope.${item.queueScope}`)
									: `${item.action === "tran" ? t("dummyBot.customActionTran") : t("dummyBot.customActionSend")} → ${channelLabel(item.channel || "team")}`,
								item.action === "send" && item.language && item.language !== "none" ? item.language : null,
							]
								.filter(Boolean)
								.join(" · ")}
						</span>
					</span>
					<span className="truncate text-[12px] text-(--text-primary)">
						{item.action === "send"
							? item.message
							: t("dummyBot.customLineCount", { count: item.count || 1 })}
					</span>
				</button>
				<Switch
					checked={item.enabled}
					onCheckedChange={() => toggleCustomCommand(index)}
					aria-label={item.enabled ? t("dummyBot.customDisable") : t("dummyBot.customEnable")}
					title={item.enabled ? t("dummyBot.customDisable") : t("dummyBot.customEnable")}
				/>
				<button
					type="button"
					className={`${iconButton} hover:text-(--signal-neg)`}
					onClick={() => removeCustomCommand(index)}
					aria-label={t("dummyBot.customRemove")}
					title={t("dummyBot.customRemove")}
				>
					<LuTrash2 className="h-3.5 w-3.5" />
				</button>
			</div>
		);
	};

	const commandsTab = (
		<div className={`${pageBodyClass} @container`}>
			<p className="max-w-3xl text-[12px] leading-5 text-(--text-secondary)">{t("dummyBot.customDesc")}</p>
			<div className="grid gap-3.5 @4xl:grid-cols-[minmax(0,1fr)_minmax(22rem,26rem)] @4xl:items-start">
				<div className="flex min-w-0 flex-col gap-3.5">
					<SectionCard
						title={t("dummyBot.customGroupCommands")}
						right={
							<button type="button" onClick={() => startNew("command")} className="flex items-center gap-1 text-[11px] font-medium text-(--text-secondary) transition-colors hover:text-(--text-primary)">
								<LuPlus className="h-3 w-3" aria-hidden="true" />
								{t("dummyBot.customNew")}
							</button>
						}
					>
						{chatCommands.length === 0 ? (
							<p className="px-3 py-4 text-center text-[11px] text-(--text-muted)">{t("dummyBot.customEmpty")}</p>
						) : (
							chatCommands.map(commandRow)
						)}
					</SectionCard>

					<SectionCard title={t("dummyBot.customGroupEvents")} count={eventCommands.length}>
						{LIFECYCLE_WHENS.map((when, position) => {
							const rows = eventCommands.filter(({ item }) => item.when === when);
							const full = rows.length >= MAX_LIFECYCLE_COMMANDS_PER_EVENT;
							return (
								<div key={when} className={position > 0 ? "mt-1 border-t border-(--line) pt-1" : ""}>
									<GroupLabel
										right={
											<span className="flex items-center gap-2">
												<span className="text-[10px] tabular-nums text-(--text-muted)">
													{rows.length}/{MAX_LIFECYCLE_COMMANDS_PER_EVENT}
												</span>
												<button
													type="button"
													disabled={full}
													onClick={() => startNew(when)}
													aria-label={`${t("dummyBot.customNew")}: ${t(`dummyBot.customWhen.${when}`)}`}
													title={t("dummyBot.customNew")}
													className={`${iconButton} h-6 w-6 hover:text-(--accent-selected) disabled:cursor-default disabled:opacity-35 disabled:hover:bg-transparent`}
												>
													<LuPlus className="h-3.5 w-3.5" />
												</button>
											</span>
										}
									>
										{t(`dummyBot.customWhen.${when}`)}
									</GroupLabel>
									{rows.length === 0 ? (
										<p className="px-3 pb-2 text-[11px] text-(--text-muted)">{t("dummyBot.customEventEmpty")}</p>
									) : (
										rows.map(commandRow)
									)}
								</div>
							);
						})}
					</SectionCard>

					<section className="rounded-[12px] border border-(--border) bg-(--surface)">
						<header className={`flex items-center justify-between gap-3 px-4 py-2 ${isPresetsOpen ? "border-b border-(--line)" : ""}`}>
							<button
								type="button"
								aria-expanded={isPresetsOpen}
								onClick={() => setPresetsOpen(!isPresetsOpen)}
								className="flex min-w-0 items-center gap-2 text-left"
							>
								<span aria-hidden="true" className="h-3 w-0.5 shrink-0 rounded-full bg-(--accent)" />
								<span className="truncate text-[12px] font-semibold text-(--text-primary)">{t("dummyBot.customPresetsTitle")}</span>
								<span className="text-[11px] tabular-nums text-(--text-muted)">{CUSTOM_BOT_COMMAND_PRESETS.length}</span>
								<LuChevronDown
									aria-hidden="true"
									className={`text-(--text-muted) transition-transform duration-150 motion-reduce:transition-none ${isPresetsOpen ? "" : "-rotate-90"}`}
								/>
							</button>
							<button
								type="button"
								disabled={starterAdditions.length === 0}
								onClick={addStarterPack}
								className="flex h-7 shrink-0 items-center gap-1 rounded-[6px] border border-(--accent-border) bg-(--accent-soft) px-2 text-[11px] font-medium text-(--accent-selected) transition-colors hover:bg-(--accent-soft-hover) disabled:cursor-default disabled:opacity-45"
							>
								<LuSparkles className="h-3 w-3" aria-hidden="true" />
								{starterAdditions.length === 0 ? t("dummyBot.customStarterPackAdded") : t("dummyBot.customStarterPack")}
							</button>
						</header>
						{isPresetsOpen && (
							<div className="p-3">
								<p className="mb-2 text-[11px] text-(--text-muted)">{t("dummyBot.customPresetsDesc")}</p>
								<div className="grid gap-1.5 [grid-template-columns:repeat(auto-fill,minmax(15rem,1fr))]">
									{CUSTOM_BOT_COMMAND_PRESETS.map((preset) => {
										const added = customPresetConflicts(customCommands, preset.command);
										const lifecycle = isLifecycleWhen(preset.command.when);
										return (
											<button
												key={preset.id}
												type="button"
												disabled={added}
												onClick={() => addPresetCommand(preset)}
												className="flex items-start justify-between gap-2 rounded-[8px] border border-(--border) bg-(--control) px-2.5 py-2 text-left transition-colors hover:border-(--accent-border) hover:bg-(--surface-hover) disabled:cursor-default disabled:opacity-55 disabled:hover:border-(--border) disabled:hover:bg-(--control)"
											>
												<div className="min-w-0 flex-1">
													<div className="flex min-w-0 items-center gap-1.5">
														<span
															className={`shrink-0 rounded-[4px] border px-1.5 py-0.5 text-[10px] leading-none ${
																lifecycle
																	? "border-(--border) bg-(--surface) text-(--text-secondary)"
																	: "border-(--accent-border) bg-(--accent-soft) font-mono text-(--accent-selected)"
															}`}
														>
															{lifecycle ? t(`dummyBot.customWhen.${preset.command.when}`) : preset.command.trigger}
														</span>
														<span className="truncate text-[12px] font-medium text-(--text-primary)">
															{t(`dummyBot.customPreset.${preset.id}.title`)}
														</span>
													</div>
													<p className="mt-1 line-clamp-2 text-[11px] leading-4 text-(--text-muted)">
														{t(`dummyBot.customPreset.${preset.id}.desc`)}
													</p>
												</div>
												<span className="mt-0.5 flex shrink-0 items-center gap-1 text-[11px]">
													{added ? (
														<>
															<LuCheck className="h-3.5 w-3.5 text-(--signal-pos)" />
															<span className="text-(--signal-pos)">{t("dummyBot.customPresetAdded")}</span>
														</>
													) : (
														<LuPlus className="h-3.5 w-3.5 text-(--text-muted)" />
													)}
												</span>
											</button>
										);
									})}
								</div>
							</div>
						)}
					</section>
				</div>

				{/*
				 * The editor stays beside the list on wide windows, so picking a row
				 * to edit never scrolls the list away. Each control is labelled; the
				 * fixed fields of an event are prose rather than inert inputs.
				 */}
				<section
					ref={editorRef}
					aria-label={editingIndex === null ? t("dummyBot.customNew") : t("dummyBot.customEditing")}
					className={`scroll-mt-5 rounded-[12px] border bg-(--surface) @4xl:sticky @4xl:top-0 ${
						editingIndex === null ? "border-(--border)" : "border-(--accent-border)"
					}`}
				>
					<header className="flex items-center justify-between gap-3 border-b border-(--line) px-4 py-2.5">
						<div className="flex min-w-0 items-center gap-2">
							<span aria-hidden="true" className="h-3 w-0.5 shrink-0 rounded-full bg-(--accent)" />
							<h2 className="truncate text-[12px] font-semibold text-(--text-primary)">
								{editingIndex === null ? t("dummyBot.customNew") : t("dummyBot.customEditing")}
							</h2>
						</div>
						{editingIndex !== null && (
							<button type="button" onClick={cancelEdit} aria-label={t("common.cancel")} title={t("common.cancel")} className={`${iconButton} hover:text-(--text-primary)`}>
								<LuX className="h-3.5 w-3.5" />
							</button>
						)}
					</header>

					<div className="flex flex-col gap-3 p-3">
						<div role="radiogroup" aria-label={t("dummyBot.customWhenLabel")} className="flex flex-col gap-1">
							<span className="text-[11px] font-medium text-(--text-secondary)">{t("dummyBot.customWhenLabel")}</span>
							<div className="grid grid-cols-4 gap-0.5 rounded-[8px] border border-(--border) bg-(--control) p-0.5">
								{CUSTOM_COMMAND_WHENS.map((when) => {
									const selected = draft.when === when;
									return (
										<button
											key={when}
											type="button"
											role="radio"
											aria-checked={selected}
											onClick={() => selectWhen(when)}
											className={`min-h-7 rounded-[6px] px-1 py-1 text-[11px] leading-tight transition-colors ${
												selected
													? "bg-(--surface) font-medium text-(--text-primary) shadow-[0_1px_2px_rgba(0,0,0,0.25)]"
													: "text-(--text-muted) hover:text-(--text-secondary)"
											}`}
										>
											{t(`dummyBot.customWhen.${when}`)}
										</button>
									);
								})}
							</div>
							{draftLifecycle && (
								<p className="text-[11px] leading-4 text-(--text-muted)">
									{draft.when === "onMatchEnd"
										? t("dummyBot.customMatchEndSnapshotNote")
										: t("dummyBot.customLifecycleNote")}
								</p>
							)}
						</div>

						<div className="grid grid-cols-2 gap-2.5">
							{draftLifecycle ? (
								/* Lifecycle events have no trigger and can only send; pick which queues and target room. */
								<>
									<Field label={t("dummyBot.customQueueScopeLabel")}>
										<SelectMenu
											value={draft.queueScope}
											onChange={(queueScope) => setDraft((current) => ({ ...current, queueScope }))}
											ariaLabel={t("dummyBot.customQueueScopeLabel")}
											className={fieldClass}
											options={CUSTOM_COMMAND_QUEUE_SCOPES.map((scope) => ({
												value: scope,
												label: t(`dummyBot.customQueueScope.${scope}`),
											}))}
										/>
									</Field>
									<Field label={t("dummyBot.customTargetLabel")}>
										<SelectMenu
											value={draft.channel}
											onChange={(channel) => setDraft((current) => ({ ...current, channel }))}
											ariaLabel={t("dummyBot.customTargetLabel")}
											className={fieldClass}
											options={channelOptions("send")}
										/>
									</Field>
								</>
							) : (
								<>
									<Field label={t("dummyBot.customTriggerLabel")}>
										<input
											ref={triggerRef}
											value={draft.trigger}
											onChange={(event) => setDraft((current) => ({ ...current, trigger: event.target.value }))}
											placeholder=".gg"
											className={`${fieldClass} font-mono`}
										/>
									</Field>
									<Field label={t("dummyBot.customActionLabel")}>
										<SelectMenu
											value={draft.action}
											onChange={(action) => setDraft((current) => normalizeCustomBotCommand({ ...current, action }))}
											ariaLabel={t("dummyBot.customActionLabel")}
											className={fieldClass}
											options={[
												{ value: "send", label: t("dummyBot.customActionSend") },
												{ value: "tran", label: t("dummyBot.customActionTran") },
											]}
										/>
									</Field>
									<Field label={t("dummyBot.customTargetLabel")}>
										<SelectMenu
											value={draft.channel}
											onChange={(channel) => setDraft((current) => ({ ...current, channel }))}
											ariaLabel={t("dummyBot.customTargetLabel")}
											className={fieldClass}
											options={channelOptions(draft.action)}
										/>
									</Field>
								</>
							)}

							{draft.action === "send" ? (
								<>
									<Field label={t("dummyBot.customLanguageLabel")} className={draftLifecycle ? "col-span-2" : ""}>
										<BotLanguageCombobox
											value={draft.language}
											onChange={(language) => setDraft((current) => ({ ...current, language }))}
											provider={provider}
											placeholder="ko-KR"
											inputClassName={fieldClass}
										/>
									</Field>
									<Field label={t("dummyBot.customMessageLabel")} className="col-span-2">
										<BotCommandMessageEditor
											value={draft.message}
											onChange={(message) => setDraft((current) => ({ ...current, message }))}
											placeholder={t("dummyBot.customMessagePlaceholder")}
										/>
									</Field>
								</>
							) : (
								<Field label={t("dummyBot.customCountLabel")}>
									<input
										type="number"
										min={1}
										max={10}
										value={draft.count}
										onChange={(event) => setDraft((current) => ({ ...current, count: Number(event.target.value) }))}
										className={`${fieldClass} font-mono`}
									/>
								</Field>
							)}
						</div>

						{(customError || draft.channel === "direct") && (
							<div className="flex flex-col gap-1">
								{customError && <p role="alert" className="text-[11px] text-(--signal-neg)">{customError}</p>}
								{draft.channel === "direct" && (
									<p className="text-[11px] leading-4 text-(--text-muted)">{t("dummyBot.customDirectRequiresRelay")}</p>
								)}
							</div>
						)}
					</div>

					<footer className="flex items-center justify-end gap-2 border-t border-(--line) px-3 py-2.5">
						{editingIndex !== null && (
							<button type="button" onClick={cancelEdit} className={secondaryButton}>
								{t("common.cancel")}
							</button>
						)}
						<button type="button" onClick={submitCustomCommand} className={primaryButton}>
							{editingIndex === null ? <LuPlus className="h-3 w-3" /> : <LuPencil className="h-3 w-3" />}
							{editingIndex === null ? t("dummyBot.customAdd") : t("common.save")}
						</button>
					</footer>
				</section>
			</div>
		</div>
	);

	const relayTab = (
		<div className={`${pageBodyClass} @container`}>
			<div className="grid gap-3.5 @3xl:grid-cols-2 @3xl:items-start">
				<SectionCard
					title={t("dummyBot.relayTitle")}
					right={
						<span className="flex items-center gap-1.5">
							<span className={`h-1.5 w-1.5 rounded-full ${relay.dot}`} aria-hidden="true" />
							<span className={relay.tone}>{t(`dummyBot.${relay.key}`)}</span>
						</span>
					}
				>
					<SectionRow>
						<span className="text-[12px] text-(--text-secondary)">{t("dummyBot.clients")}</span>
						<span className="text-[12px] tabular-nums text-(--text-primary)">{launch?.activeConnections ?? 0}</span>
					</SectionRow>
					<SectionRow>
						<span className="text-[12px] text-(--text-secondary)">{t("dummyBot.presenceMasking")}</span>
						<span className="text-[12px] text-(--text-primary)">{presenceMode}</span>
					</SectionRow>
					<SectionRow>
						<span className="text-[12px] text-(--text-secondary)">{t("dummyBot.lobbyForwarding")}</span>
						<span className="text-[12px] text-(--text-primary)">
							{t(state?.presence?.connectToMuc ? "dummyBot.enabled" : "dummyBot.disabled")}
						</span>
					</SectionRow>
					<SectionRow>
						<span className="shrink-0 text-[12px] text-(--text-secondary)">{t("dummyBot.endpoint")}</span>
						<span className="truncate font-mono text-[11px] text-(--text-muted)">{launch?.url ?? "—"}</span>
					</SectionRow>
					{launch?.running === false && (
						<SectionRow leader={false}>
							<ClientConfigWakeButton running={launch?.running ?? null} disabled={launchBusy} from="dummyBot"
								onReady={status => setLaunch(current => current ? { ...current, running: true, url: status.url ?? current.url } : current)} />
						</SectionRow>
					)}
					{launch?.lastWarning && <p className="px-3 pt-1 pb-1.5 text-[11px] leading-4 text-(--signal-warn)">{launch.lastWarning}</p>}
				</SectionCard>

				<SectionCard title={t("dummyBot.launchTitle")}>
					<div className="flex flex-col gap-3 px-2 py-1.5">
						<div>
							<p className="text-[12px] text-(--text-primary)">{t("dummyBot.launchWithRelay")}</p>
							{/*
							 * `--client-config-url` is only read at process start, so the backend
							 * refuses while a client is alive. Saying so beats a dead button.
							 */}
							<p className="mt-0.5 break-all text-[11px] leading-4 text-(--text-muted)">
								{launch?.riotClientRunning === true
									? t("dummyBot.launchBlocked")
									: launch?.url ? `--client-config-url=${launch.url}` : "—"}
							</p>
						</div>
						<div className="grid grid-cols-2 gap-2">
							<button type="button" onClick={() => startLaunch("riot_launch_normal")} disabled={launchDisabled} className={secondaryButton}>
								<LuPlay className="h-3 w-3" />
								{t("dummyBot.launchNormal")}
							</button>
							<button type="button" onClick={() => startLaunch("riot_launch_with_config")} disabled={launchDisabled} className={primaryButton}>
								<LuPlay className="h-3 w-3" />
								{t("dummyBot.launch")}
							</button>
						</div>
						{launchError && <p className="text-[11px] text-(--signal-neg)">{launchError}</p>}
					</div>
				</SectionCard>
			</div>

			<SectionCard
				title={t("dummyBot.diagnoseTitle")}
				right={
					<button
						type="button"
						onClick={() => invoke("logs_open").catch(reportIpcError)}
						className="flex items-center gap-1 text-[11px] font-medium text-(--text-secondary) transition-colors hover:text-(--text-primary)"
					>
						<LuFolderOpen className="h-3.5 w-3.5" aria-hidden="true" />
						{t("dummyBot.diagnoseLogs")}
					</button>
				}
			>
				<div className="flex items-center gap-3 px-2 py-1.5">
					<p className="min-w-0 flex-1 text-[11px] leading-4 text-(--text-muted)">{t("dummyBot.diagnoseDesc")}</p>
					<button type="button" onClick={runDiagnostics} disabled={diagBusy} className={`${secondaryButton} shrink-0`}>
						<LuActivity className={`h-3.5 w-3.5 ${diagBusy ? "animate-pulse" : ""}`} />
						{diagBusy ? t("dummyBot.diagnosing") : t("dummyBot.diagnose")}
					</button>
				</div>
				{diagError && <p className="px-2 pb-1.5 text-[11px] text-(--signal-neg)">{diagError}</p>}
				{diagResult && (
					<div className="mx-2 mt-1 mb-1 rounded-[8px] border border-(--line)">
						{diagResult.checks.map((check) => {
							const tone = statusTone(check.status);
							return (
								<div key={check.id} className="flex items-start gap-2.5 border-b border-(--line) px-3 py-2 text-[11px] leading-4 last:border-b-0">
									<span className={`mt-1.5 h-1.5 w-1.5 shrink-0 rounded-full ${tone.dot}`} aria-hidden="true" />
									<span className={`w-32 shrink-0 font-medium ${tone.text}`}>
										{t(`dummyBot.diagnoseCheck.${check.id}`, { defaultValue: check.id })}
									</span>
									<span className="min-w-0 flex-1 break-words font-mono text-(--text-secondary)">{check.detail}</span>
								</div>
							);
						})}
						<div className="flex justify-end border-t border-(--line) px-2 py-1.5">
							<button
								type="button"
								onClick={copyDiagnosticReport}
								className="flex h-7 items-center gap-1.5 rounded-[6px] px-2.5 text-[11px] font-medium text-(--text-secondary) transition-colors hover:bg-(--surface-hover) hover:text-(--text-primary)"
							>
								{diagCopied ? <LuCheck className="h-3 w-3 text-(--signal-pos)" /> : <LuCopy className="h-3 w-3" />}
								{diagCopied ? t("dummyBot.diagnoseCopied") : t("dummyBot.diagnoseCopy")}
							</button>
						</div>
					</div>
				)}
			</SectionCard>
		</div>
	);

	/*
	 * Spelled out rather than looped over key names where possible: a static
	 * `t("…")` is what i18n extraction tooling can actually see.
	 */
	const referenceTab = (
		<div className={`${pageBodyClass} @container`}>
			<p className="max-w-3xl text-[12px] leading-5 text-(--text-secondary)">{t("dummyBot.prefixNote")}</p>
			<div className="grid gap-3.5 @4xl:grid-cols-2 @4xl:items-start">
				<div className="flex min-w-0 flex-col gap-3.5">
					<SectionCard title={t("dummyBot.referenceGroupPresence")}>
						{/*
						 * The seven presence toggles are one word each, so they read as the
						 * lookup table they are rather than seven full blocks.
						 */}
						{(
							[
								["$online", "online"],
								["$offline", "offline"],
								["$mobile", "mobile"],
								["$enable", "enable"],
								["$disable", "disable"],
								["$status", "status"],
								["$help", "help"],
							] as const
						).map(([syntax, key]) => (
							<SectionRow key={syntax}>
								<span className="font-mono text-[12px] text-(--accent-selected)">{syntax}</span>
								<span className="text-[11px] text-(--text-secondary)">{t(`dummyBot.command.${key}`)}</span>
							</SectionRow>
						))}
					</SectionCard>
					<SectionCard title={t("dummyBot.referenceGroupMatch")}>
						{["who", "rr", "last", "met", "help"].map((command) => (
							<ReferenceItem key={command} syntax={t(`dummyBot.${command}Syntax`)} desc={t(`dummyBot.${command}Desc`)} />
						))}
					</SectionCard>
					{/* You name who is raging; the bot answers them calmly and keeps you posted. */}
					<SectionCard title={t("dummyBot.rageTitle")}>
						<ReferenceItem syntax={t("dummyBot.rageSyntax")} desc={t("dummyBot.rageDesc")} example={t("dummyBot.rageExample")} />
						<div className="flex flex-col gap-2 px-3 pb-2.5 pt-1">
							<ChoiceSwitch
								label={t("dummyBot.rageStyleLabel")}
								value={rageStyle}
								options={[
									{ value: "roast", label: t("dummyBot.rageStyleRoast") },
									{ value: "calm", label: t("dummyBot.rageStyleCalm") },
								]}
								onChange={(style) => {
									setRageStyle(style);
									invoke("config_set", { args: ["rageStyle", style] }).catch(reportIpcError);
								}}
							/>
							{rageStyle !== "calm" && (
								<span className="text-[11px] leading-4 text-(--text-muted)">{t("dummyBot.rageRoastHint")}</span>
							)}
						</div>
						{rageStyle === "calm" && (
							<div className="flex flex-col gap-2 px-3 pb-2.5">
								<div role="radiogroup" aria-label={t("dummyBot.rageModeLabel")} className="grid grid-cols-2 gap-0.5 rounded-[8px] border border-(--border) bg-(--control) p-0.5">
									{(["fixed", "ai"] as const).map((mode) => (
										<button
											key={mode}
											type="button"
											role="radio"
											aria-checked={rageMode === mode}
											disabled={rageMode === null}
											data-rage-mode={mode}
											onClick={() => {
												setRageMode(mode);
												invoke("config_set", { args: ["rageReplyMode", mode] }).catch(reportIpcError);
											}}
											className={`flex h-7 items-center justify-center gap-1.5 rounded-[6px] text-[11px] font-medium transition-colors ${
												rageMode === mode
													? "bg-(--surface) text-(--text-primary) shadow-[0_1px_2px_rgba(0,0,0,0.25)]"
													: "text-(--text-muted) hover:text-(--text-secondary)"
											}`}
										>
											{mode === "ai" && <LuSparkles className="h-3 w-3 text-(--accent-selected)" aria-hidden="true" />}
											{t(mode === "ai" ? "dummyBot.rageModeAi" : "dummyBot.rageModeFixed")}
										</button>
									))}
								</div>
								{rageMode === "ai" && (
									<label className="flex flex-col gap-1">
										<span className="text-[11px] font-medium text-(--text-secondary)">{t("dummyBot.rageAiPromptLabel")}</span>
										<textarea
											data-rage-ai-prompt=""
											value={rageAiPrompt ?? ""}
											rows={3}
											maxLength={500}
											onChange={(event) => setRageAiPrompt(event.target.value)}
											onBlur={() => {
												invoke("config_set", { args: ["rageAiPrompt", (rageAiPrompt ?? "").trim()] }).catch(reportIpcError);
											}}
											placeholder={t("dummyBot.rageAiPromptPlaceholder")}
											className={`${fieldClass} resize-y leading-5`}
										/>
										<span className="text-[11px] leading-4 text-(--text-muted)">
											{t("dummyBot.rageAiPromptHint")}
											{!aiConfigured && <> {t("ai.configureHint")}</>}
										</span>
									</label>
								)}
								<label className="flex flex-col gap-1">
									<span className="text-[11px] font-medium text-(--text-secondary)">
										{t(rageMode === "ai" ? "dummyBot.rageFallbackLabel" : "dummyBot.rageReplyLabel")}
									</span>
									<input
										data-rage-reply=""
										value={rageReply ?? ""}
										disabled={rageReply === null}
										maxLength={200}
										onChange={(event) => setRageReply(event.target.value)}
										onBlur={() => {
											invoke("config_set", { args: ["rageReply", (rageReply ?? "").trim()] }).catch(reportIpcError);
										}}
										placeholder={t("dummyBot.rageReplyPlaceholder")}
										className={`${fieldClass} h-8`}
									/>
									<span className="text-[11px] leading-4 text-(--text-muted)">{t("dummyBot.rageReplyHint")}</span>
								</label>
							</div>
						)}
					</SectionCard>
					{/* Roasts for /bs and /rage in Roast style: the generator or the AI provider. */}
					<SectionCard title={t("dummyBot.bsTitle")}>
						<ReferenceItem syntax={t("dummyBot.bsSyntax")} desc={t("dummyBot.bsDesc")} example={t("dummyBot.bsExample")} />
						<div className="flex flex-col gap-2 px-3 pb-2.5 pt-1">
							<ChoiceSwitch
								label={t("dummyBot.roastModeLabel")}
								value={roastMode}
								options={[
									{ value: "generator", label: t("dummyBot.roastModeGenerator") },
									{ value: "ai", label: t("dummyBot.roastModeAi"), ai: true },
								]}
								onChange={(mode) => {
									setRoastMode(mode);
									invoke("config_set", { args: ["roastMode", mode] }).catch(reportIpcError);
								}}
							/>
							{roastMode === "ai" && (
								<label className="flex flex-col gap-1">
									<span className="text-[11px] font-medium text-(--text-secondary)">{t("dummyBot.roastAiPromptLabel")}</span>
									<textarea
										data-roast-ai-prompt=""
										value={roastAiPrompt ?? ""}
										rows={3}
										maxLength={500}
										onChange={(event) => setRoastAiPrompt(event.target.value)}
										onBlur={() => {
											invoke("config_set", { args: ["roastAiPrompt", (roastAiPrompt ?? "").trim()] }).catch(reportIpcError);
										}}
										placeholder={t("dummyBot.roastAiPromptPlaceholder")}
										className={`${fieldClass} resize-y leading-5`}
									/>
									<span className="text-[11px] leading-4 text-(--text-muted)">
										{t("dummyBot.roastAiPromptHint")}
										{!aiConfigured && <> {t("ai.configureHint")}</>}
									</span>
								</label>
							)}
							<label className="flex flex-col gap-1">
								<span className="text-[11px] font-medium text-(--text-secondary)">
									{t(roastMode === "ai" ? "dummyBot.roastLinesFallbackLabel" : "dummyBot.roastLinesLabel")}
								</span>
								<input
									data-roast-lines=""
									value={roastLines ?? ""}
									disabled={roastLines === null}
									maxLength={800}
									onChange={(event) => setRoastLines(event.target.value)}
									onBlur={() => {
										invoke("config_set", { args: ["roastLines", (roastLines ?? "").trim()] }).catch(reportIpcError);
									}}
									placeholder={t("dummyBot.roastLinesPlaceholder")}
									className={`${fieldClass} h-8`}
								/>
								<span className="text-[11px] leading-4 text-(--text-muted)">{t("dummyBot.roastLinesHint")}</span>
							</label>
						</div>
					</SectionCard>
				</div>
				<div className="flex min-w-0 flex-col gap-3.5">
					<SectionCard title={t("dummyBot.commandsTitle")}>
						<ReferenceItem syntax={t("dummyBot.translateSyntax")} desc={t("dummyBot.translateDesc")} example={t("dummyBot.translateExample")} />
						<ReferenceItem syntax={t("dummyBot.historySyntax")} desc={t("dummyBot.historyDesc")} example={t("dummyBot.historyExample")} />
						<ReferenceItem syntax={t("dummyBot.asciiSyntax")} desc={t("dummyBot.asciiDesc")} example={t("dummyBot.asciiExample")} />
						<ReferenceItem syntax={t("dummyBot.aiSyntax")} desc={t("dummyBot.aiDesc")} example={t("dummyBot.aiExample")} />
						<ReferenceItem syntax={t("dummyBot.askSyntax")} desc={t("dummyBot.askDesc")} example={t("dummyBot.askExample")} />
					</SectionCard>
					<SectionCard title={t("dummyBot.referenceGroupParty")}>
						{["partyJoin", "partyLeave", "codeCreate"].map((command) => (
							<ReferenceItem key={command} syntax={t(`dummyBot.${command}Syntax`)} desc={t(`dummyBot.${command}Desc`)} />
						))}
						<ReferenceItem syntax={t("dummyBot.dodgeSyntax")} desc={t("dummyBot.dodgeDesc")} />
					</SectionCard>
				</div>
			</div>
		</div>
	);

	const botTabs = ["commands", "relay", "conversation", "reference"] as const;
	const [instantTab, setInstantTab] = useState(false);

	return <div className="flex h-full min-h-0 flex-col">
		<PageHeader
			icon={<LuBot className="text-lg" />}
			title={t("dummyBot.title")}
			subtitle={state?.displayName}
			tabs={
				<PageTabs
					label={t("dummyBot.title")}
					value={tab}
					onChange={setTab}
					onInputModality={(modality) => setInstantTab(modality === "keyboard")}
					tabs={[
						{ id: "commands", label: t("dummyBot.customTitle"), icon: <LuTerminal /> },
						{ id: "relay", label: t("dummyBot.tabRelay"), icon: <LuRadioTower /> },
						{ id: "conversation", label: t("dummyBot.tabConversation"), icon: <LuMessagesSquare /> },
						{ id: "reference", label: t("dummyBot.tabReference"), icon: <LuBookOpen /> },
					]}
				/>
			}
		>
			{/* Always-visible relay state; the commands only run through it. */}
			<button
				type="button"
				onClick={() => {
					setInstantTab(false);
					setTab("relay");
				}}
				title={t("dummyBot.relayTitle")}
				className="flex h-7 items-center gap-1.5 rounded-full border border-(--border) bg-(--control) px-2.5 text-[11px] transition-colors hover:bg-(--surface-hover)"
			>
				<span className={`h-1.5 w-1.5 rounded-full ${relay.dot}`} aria-hidden="true" />
				<span className={relay.tone}>{t(`dummyBot.${relay.key}`)}</span>
				{(launch?.activeConnections ?? 0) > 1 && (
					<span className="tabular-nums text-(--text-muted)">×{launch?.activeConnections}</span>
				)}
			</button>
		</PageHeader>
		<TabPanelContent
			activeKey={tab}
			index={botTabs.indexOf(tab)}
			instant={instantTab}
			className="flex min-h-0 flex-1 flex-col"
		>
			{tab === "commands" && commandsTab}
			{tab === "relay" && relayTab}
			{tab === "conversation" && <ConversationPanel botName={botName} />}
			{tab === "reference" && referenceTab}
		</TabPanelContent>
	</div>;
};

export default DummyBot;
