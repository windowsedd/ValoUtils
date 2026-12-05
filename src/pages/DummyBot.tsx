import { reportIpcError } from "@/util/ipc";
import { SelectMenu } from "@/components/select-menu";
import { ClientConfigWakeButton } from "@/components/client-config-wake-button";
import { invoke } from "@tauri-apps/api/core";
import { PageHeader, SectionCard, SectionRow, pageBodyClass } from "@/components/section-card";
import { useCallback,  useEffect, useRef, useState, type ReactNode  } from "react";
import { useTranslation } from "react-i18next";
import { LuActivity, LuBot, LuCheck, LuChevronDown, LuChevronRight, LuCopy, LuFolderOpen, LuPencil, LuPlay, LuPlus, LuPower, LuSparkles, LuTrash2, LuX } from "react-icons/lu";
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
import type { TranslationProvider } from "@/util/translation-languages";

type Message = { id: string; body: string; timestamp: string; isSelf: boolean };
type FakePlayerState = {
	success: boolean;
	displayName: string;
	messages: Message[];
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

const fieldClass =
	"min-w-0 w-full rounded-[6px] border border-(--border) bg-(--control) px-2 py-1.5 text-[12px] text-(--text-primary) outline-none focus-visible:border-(--accent) focus-visible:shadow-[0_0_0_2px_var(--accent-soft)]";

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
		<span className="text-[10px] uppercase tracking-widest text-(--text-muted)">{label}</span>
		{children}
	</label>
);

const DummyBot = () => {
	const { t } = useTranslation();
	const channelOptions = (action: CustomBotCommand["action"]) =>
		channelsForCustomCommand(action).map((channel) => ({
			value: channel,
			label: channel === "direct" ? t("dummyBot.customTargetDirect") : channel,
		}));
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
	const [referenceOpen, setReferenceOpen] = useState(false);
	/** Drives the language list; the bot translates through whichever provider Settings picked. */
	const [provider, setProvider] = useState<TranslationProvider>("google");
	const transcriptRef = useRef<HTMLDivElement>(null);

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
const applyState = (message: any) => { try { setState(message); } catch { /* ignore */ } };

const applyLaunch = (message: any) => { try { setLaunch(message); } catch { /* ignore */ } };

const applyConfig = (message: any) => {
			try {
				const config = message as {
					botCustomCommands?: unknown;
					translatorProvider?: unknown;
				};
				setCustomCommands(normalizeCustomBotCommands(config.botCustomCommands));
				setProvider(config.translatorProvider === "deepl" || config.translatorProvider === "ai" ? config.translatorProvider : "google");
			} catch { /* ignore */ }
		};

		let active = true;

		const poll = () => { invoke<any>("fake_player_state").then(reply => { if (active) applyState(reply); }).catch(error => { if (active) applyState({ success: false, error: String(error) }); }); invoke<any>("client_config_status").then(reply => { if (active) applyLaunch(reply); }).catch(error => { if (active) applyLaunch({ success: false, error: String(error) }); }); invoke<any>("config_get_all").then(reply => { if (active) applyConfig(reply); }).catch(error => { if (active) applyConfig({ success: false, error: String(error) }); }); };
		poll();
		const timer = setInterval(poll, 2000);
		return () => {active = false;

			clearInterval(timer);

		};
	}, [t]);

	const removeCustomCommand = (index: number) => {
		// Indices shift on delete, so an open editor would silently retarget.
		if (editingIndex !== null) setEditingIndex(null);
		setDraft((current) => normalizeCustomBotCommand({ ...current, when: "command", trigger: "", message: "" }));
		setCustomError(null);
		saveCustomCommands(customCommands.filter((_, commandIndex) => commandIndex !== index));
	};

	const saveCustomCommands = (next: CustomBotCommand[]) => {
		const normalized = normalizeCustomBotCommands(next);
		setCustomCommands(normalized);
		invoke("config_set", { args: ["botCustomCommands", normalized] }).catch(reportIpcError);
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

	const selectWhen = (when: CustomCommandWhen) => {
		const others = customCommands.filter((_, index) => index !== editingIndex);
		if (isLifecycleWhen(when)) {
			const sameEvent = others.filter((item) => item.when === when);
			if (sameEvent.length >= MAX_LIFECYCLE_COMMANDS_PER_EVENT) {
				setCustomError(t("dummyBot.customLifecycleLimit", { max: MAX_LIFECYCLE_COMMANDS_PER_EVENT }));
				return;
			}
			const usedChannels = new Set(sameEvent.map((item) => item.channel));
			const preferredChannel = usedChannels.has(draft.channel)
				? channelsForCustomCommand("send").find((channel) => !usedChannels.has(channel)) ?? draft.channel
				: draft.channel;
			const nextScope = isLifecycleWhen(draft.when) ? draft.queueScope : "standard";
			setDraft((current) =>
				normalizeCustomBotCommand({ ...current, when, channel: preferredChannel, queueScope: nextScope }),
			);
			setCustomError(null);
			return;
		}
		setDraft((current) =>
			normalizeCustomBotCommand({ ...current, when, queueScope: "all", trigger: "", action: "send", channel: "team" }),
		);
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

	const diagnosticDot = (status: DiagnosticCheck["status"]) =>
		status === "ok"
			? "bg-(--signal-pos)"
			: status === "warn"
				? "bg-(--signal-warn)"
				: "bg-(--signal-neg)";

	const diagnosticTone = (status: DiagnosticCheck["status"]) =>
		status === "ok"
			? "text-(--signal-pos)"
			: status === "warn"
				? "text-(--signal-warn)"
				: "text-(--signal-neg)";

	useEffect(() => { if (transcriptRef.current) transcriptRef.current.scrollTop = transcriptRef.current.scrollHeight; }, [state?.messages.length]);
	const messages = state?.messages ?? [];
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
	const presenceMode = state?.presence.enabled
		? t(`dummyBot.mode.${state.presence.mode}`, { defaultValue: state.presence.mode })
		: t("dummyBot.disabled");

	return <div className="flex h-full min-h-0 flex-col">
		<PageHeader icon={<LuBot className="text-lg" />} title={t("dummyBot.title")} subtitle={state?.displayName} />
		<div className={pageBodyClass}>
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
					<span className="text-[12px] tabular-nums text-(--text-primary)">
						{launch?.activeConnections ?? 0}
					</span>
				</SectionRow>
				<SectionRow>
					<span className="text-[12px] text-(--text-secondary)">{t("dummyBot.presenceMasking")}</span>
					<span className="text-[12px] text-(--text-primary)">{presenceMode}</span>
				</SectionRow>
				<SectionRow>
					<span className="text-[12px] text-(--text-secondary)">{t("dummyBot.lobbyForwarding")}</span>
					<span className="text-[12px] text-(--text-primary)">
						{t(state?.presence.connectToMuc ? "dummyBot.enabled" : "dummyBot.disabled")}
					</span>
				</SectionRow>
				<SectionRow>
					<span className="text-[12px] text-(--text-secondary)">{t("dummyBot.endpoint")}</span>
					<span className="truncate font-mono text-[11px] text-(--text-muted)">
						{launch?.url ?? "—"}
					</span>
				</SectionRow>
				{launch?.running === false && <SectionRow leader={false}>
					<ClientConfigWakeButton running={launch?.running ?? null} disabled={launchBusy} from="dummyBot"
						onReady={status => setLaunch(current => current ? { ...current, running: true, url: status.url ?? current.url } : current)} />
				</SectionRow>}
				<SectionRow leader={false}>
					<div className="min-w-0 flex-1">
						<p className="text-[12px] text-(--text-primary)">{t("dummyBot.launchWithRelay")}</p>
						{/*
						 * `--client-config-url` is only read at process start, so the backend
						 * refuses while a client is alive. Saying so beats a dead button.
						 */}
						<p className="mt-0.5 text-[11px] leading-4 text-(--text-muted)">
							{launch?.riotClientRunning === true
								? t("dummyBot.launchBlocked")
								: launch?.url ? `--client-config-url=${launch.url}` : "—"}
						</p>
					</div>
					<div className="flex shrink-0 items-center gap-2">
						<button
							type="button"
							onClick={() => { setLaunchBusy(true); setLaunchError(null); invoke<any>("riot_launch_normal", { args: ["valorant", "live"] }).then(launched).catch(error => launched({ success: false, error: String(error) })); }}
							disabled={launchDisabled}
							className="flex h-8 items-center gap-1.5 rounded-[6px] border border-(--border) bg-(--control) px-3 text-[12px] font-medium text-(--text-primary) transition-colors hover:bg-(--surface-hover) disabled:cursor-not-allowed disabled:opacity-40"
						>
							<LuPlay className="h-3 w-3" />
							{t("dummyBot.launchNormal")}
						</button>
						<button
							type="button"
							onClick={() => { setLaunchBusy(true); setLaunchError(null); invoke<any>("riot_launch_with_config", { args: ["valorant", "live"] }).then(launched).catch(error => launched({ success: false, error: String(error) })); }}
							disabled={launchDisabled}
							className="flex h-8 items-center gap-1.5 rounded-[6px] border border-(--accent-border) bg-(--accent-soft) px-3 text-[12px] font-medium text-(--accent-selected) transition-colors hover:bg-(--accent-soft-hover) disabled:cursor-not-allowed disabled:opacity-40"
						>
							<LuPlay className="h-3 w-3" />
							{t("dummyBot.launch")}
						</button>
					</div>
				</SectionRow>
				{launchError && <p className="px-2.5 pb-1 text-[11px] text-(--signal-neg)">{launchError}</p>}
				{launch?.lastWarning && <p className="px-2.5 pb-1 text-[11px] text-(--signal-warn)">{launch.lastWarning}</p>}
				<SectionRow leader={false}>
					<div className="min-w-0 flex-1">
						<p className="text-[12px] text-(--text-primary)">{t("dummyBot.diagnoseTitle")}</p>
						<p className="mt-0.5 text-[11px] leading-4 text-(--text-muted)">
							{t("dummyBot.diagnoseDesc")}
						</p>
					</div>
					<div className="flex shrink-0 items-center gap-2">
						<button
							type="button"
							onClick={() => invoke("logs_open").catch(reportIpcError)}
							className="flex h-8 items-center gap-1.5 rounded-[6px] border border-(--border) bg-(--control) px-2.5 text-[12px] font-medium text-(--text-secondary) transition-colors hover:bg-(--surface-hover) hover:text-(--text-primary)"
						>
							<LuFolderOpen className="h-3.5 w-3.5" />
							{t("dummyBot.diagnoseLogs")}
						</button>
						<button
							type="button"
							onClick={runDiagnostics}
							disabled={diagBusy}
							className="flex h-8 items-center gap-1.5 rounded-[6px] border border-(--border) bg-(--control) px-3 text-[12px] font-medium text-(--text-primary) transition-colors hover:bg-(--surface-hover) disabled:cursor-not-allowed disabled:opacity-40"
						>
							<LuActivity className={`h-3.5 w-3.5 ${diagBusy ? "animate-pulse" : ""}`} />
							{diagBusy ? t("dummyBot.diagnosing") : t("dummyBot.diagnose")}
						</button>
					</div>
				</SectionRow>
				{diagError && <p className="px-2.5 pb-2 text-[11px] text-(--signal-neg)">{diagError}</p>}
				{diagResult && (
					<div className="mx-2.5 mb-2.5 rounded-[6px] border border-(--border) bg-(--control) px-3 py-2.5">
						<div className="space-y-1.5">
							{diagResult.checks.map((check) => (
								<div key={check.id} className="flex items-start gap-2 text-[11px] leading-4">
									<span
										className={`mt-1.5 h-1.5 w-1.5 shrink-0 rounded-full ${diagnosticDot(check.status)}`}
										aria-hidden="true"
									/>
									<span className={`w-28 shrink-0 font-medium ${diagnosticTone(check.status)}`}>
										{t(`dummyBot.diagnoseCheck.${check.id}`, { defaultValue: check.id })}
									</span>
									<span className="min-w-0 flex-1 break-words font-mono text-[11px] text-(--text-secondary)">
										{check.detail}
									</span>
								</div>
							))}
						</div>
						<div className="mt-2.5 flex items-center justify-end border-t border-(--line) pt-2">
							<button
								type="button"
								onClick={copyDiagnosticReport}
								className="flex h-7 items-center gap-1.5 rounded-[6px] border border-(--border) bg-(--surface) px-2.5 text-[11px] font-medium text-(--text-primary) transition-colors hover:bg-(--surface-hover)"
							>
								{diagCopied ? <LuCheck className="h-3 w-3 text-(--signal-pos)" /> : <LuCopy className="h-3 w-3" />}
								{diagCopied ? t("dummyBot.diagnoseCopied") : t("dummyBot.diagnoseCopy")}
							</button>
						</div>
					</div>
				)}
			</SectionCard>

			<SectionCard title={t("dummyBot.customTitle")} count={customCommands.length}>
				<p className="px-2.5 pb-1.5 text-[11px] leading-4 text-(--text-muted)">{t("dummyBot.customDesc")}</p>

				{customCommands.length === 0 && (
					<p className="px-2.5 py-4 text-center text-[11px] text-(--text-muted)">
						{t("dummyBot.customEmpty")}
					</p>
				)}

				{customCommands.map((item, index) => {
					const lifecycle = isLifecycleWhen(item.when);
					const direct = item.channel === "direct";
					const disabled = !item.enabled;
					return (
						<SectionRow
							key={`${item.when}:${item.trigger}:${index}`}
							leader={false}
							className={`${editingIndex === index ? "bg-(--accent-soft)" : ""} ${disabled ? "opacity-55" : ""}`}
						>
							{/* Trigger or event name — the thing you'd scan the list for. */}
							<span
								className={`shrink-0 rounded-[5px] border px-1.5 py-0.5 text-[11px] ${
									lifecycle
										? "border-(--border) bg-(--control) text-(--text-secondary)"
										: "border-(--accent-border) bg-(--accent-soft) font-mono text-(--accent-selected)"
								}`}
							>
								{lifecycle ? t(`dummyBot.customWhen.${item.when}`) : item.trigger}
							</span>
							<div className="flex min-w-0 flex-1 items-center gap-1.5">
								<span className="shrink-0 text-[11px] text-(--text-muted)">
									{item.action === "tran"
										? t("dummyBot.customActionTran")
										: t("dummyBot.customActionSend")}
								</span>
								<span className="shrink-0 text-[11px] text-(--text-secondary)">
									{direct ? t("dummyBot.customTargetDirect") : item.channel || "team"}
								</span>
								{lifecycle && item.queueScope !== "all" && (
									<span className="shrink-0 rounded-[4px] border border-(--border) bg-(--control) px-1 py-0.5 text-[10px] leading-none text-(--text-muted)">
										{t(`dummyBot.customQueueScopeShort.${item.queueScope}`)}
									</span>
								)}
								{item.action === "send" && item.language && item.language !== "none" && (
									<span className="shrink-0 font-mono text-[10px] text-(--text-muted)">{item.language}</span>
								)}
								<span className="truncate text-[11px] text-(--text-primary)">
									{item.action === "send"
										? item.message
										: t("dummyBot.customLineCount", { count: item.count || 1 })}
								</span>
							</div>
							<div className="flex shrink-0 items-center gap-0.5">
								<button
									type="button"
									aria-pressed={item.enabled}
									className={`rounded-[5px] p-1.5 transition-colors hover:bg-(--surface-hover) ${
										item.enabled ? "text-(--signal-pos)" : "text-(--text-muted)"
									}`}
									onClick={() => toggleCustomCommand(index)}
									aria-label={item.enabled ? t("dummyBot.customDisable") : t("dummyBot.customEnable")}
									title={item.enabled ? t("dummyBot.customDisable") : t("dummyBot.customEnable")}
								>
									<LuPower className="h-3 w-3" />
								</button>
								<button
									type="button"
									className="rounded-[5px] p-1.5 text-(--text-muted) transition-colors hover:bg-(--surface-hover) hover:text-(--accent-selected)"
									onClick={() => startEdit(index)}
									aria-label={t("dummyBot.customEdit")}
									title={t("dummyBot.customEdit")}
								>
									<LuPencil className="h-3 w-3" />
								</button>
								<button
									type="button"
									className="rounded-[5px] p-1.5 text-(--text-muted) transition-colors hover:bg-(--surface-hover) hover:text-(--signal-neg)"
									onClick={() => removeCustomCommand(index)}
									aria-label={t("dummyBot.customRemove")}
									title={t("dummyBot.customRemove")}
								>
									<LuTrash2 className="h-3 w-3" />
								</button>
							</div>
						</SectionRow>
					);
				})}

				{(() => {
					const isPresetsOpen = presetsOpen ?? customCommands.length === 0;
					return (
						<div className="mt-1 border-t border-(--line) px-2.5 py-2">
							<div className="flex items-center justify-between gap-2">
								<button
									type="button"
									aria-expanded={isPresetsOpen}
									onClick={() => setPresetsOpen(!isPresetsOpen)}
									className="flex items-center gap-1.5 text-left text-[10px] font-medium uppercase tracking-widest text-(--text-muted) transition-colors hover:text-(--text-primary)"
								>
									{isPresetsOpen ? (
										<LuChevronDown className="h-3.5 w-3.5" aria-hidden="true" />
									) : (
										<LuChevronRight className="h-3.5 w-3.5" aria-hidden="true" />
									)}
									<span>{t("dummyBot.customPresetsTitle")}</span>
									<span className="font-mono text-[10px] opacity-70">({CUSTOM_BOT_COMMAND_PRESETS.length})</span>
								</button>
								<button
									type="button"
									disabled={starterAdditions.length === 0}
									onClick={addStarterPack}
									className="flex h-6 items-center gap-1 rounded-[5px] border border-(--accent-border) bg-(--accent-soft) px-2 text-[11px] font-medium text-(--accent-selected) transition-colors hover:bg-(--accent-soft-hover) disabled:cursor-default disabled:opacity-45"
								>
									<LuSparkles className="h-3 w-3" aria-hidden="true" />
									{starterAdditions.length === 0
										? t("dummyBot.customStarterPackAdded")
										: t("dummyBot.customStarterPack")}
								</button>
							</div>
							{isPresetsOpen && (
								<>
									<p className="mt-1 text-[11px] text-(--text-muted)">{t("dummyBot.customPresetsDesc")}</p>
									<div className="mt-2 grid grid-cols-1 gap-1.5 pb-1 sm:grid-cols-2">
										{CUSTOM_BOT_COMMAND_PRESETS.map((preset) => {
											const added = customPresetConflicts(customCommands, preset.command);
											const lifecycle = isLifecycleWhen(preset.command.when);
											return (
												<button
													key={preset.id}
													type="button"
													disabled={added}
													onClick={() => addPresetCommand(preset)}
													className="flex items-start justify-between gap-2 rounded-[6px] border border-(--border) bg-(--control) px-2.5 py-2 text-left transition-colors hover:border-(--accent-border) hover:bg-(--surface-hover) disabled:cursor-default disabled:opacity-55 disabled:hover:border-(--border) disabled:hover:bg-(--control)"
												>
													<div className="min-w-0 flex-1">
														<div className="flex flex-wrap items-center gap-1.5">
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
														<p className="mt-1 line-clamp-1 text-[11px] leading-4 text-(--text-muted)">
															{t(`dummyBot.customPreset.${preset.id}.desc`)}
														</p>
													</div>
													<span className="mt-0.5 flex shrink-0 items-center gap-1 text-[11px] text-(--text-muted)">
														{added ? (
															<>
																<LuCheck className="h-3.5 w-3.5 text-(--signal-pos)" />
																<span className="text-(--signal-pos)">{t("dummyBot.customPresetAdded")}</span>
															</>
														) : (
															<LuPlus className="h-3.5 w-3.5" />
														)}
													</span>
												</button>
											);
										})}
									</div>
								</>
							)}
						</div>
					);
				})()}

				{/*
				 * The builder used to be six bare controls in one row, two of them
				 * `readOnly` inputs standing in for static text. Labelled fields in
				 * their own panel say what each one sets, and the fixed fields are now
				 * prose rather than boxes you can click but not edit.
				 */}
				<div className="border-t border-(--line) px-2.5 pt-2.5">
					<p className="mb-2 text-[10px] font-medium uppercase tracking-widest text-(--text-muted)">
						{editingIndex === null ? t("dummyBot.customNew") : t("dummyBot.customEditing")}
					</p>
				<div className="grid grid-cols-2 gap-2 sm:grid-cols-4">
					<Field label={t("dummyBot.customWhenLabel")}>
						<SelectMenu
							value={draft.when}
							onChange={selectWhen}
							ariaLabel={t("dummyBot.customWhenLabel")}
							className={fieldClass}
							options={CUSTOM_COMMAND_WHENS.map((when) => ({ value: when, label: t(`dummyBot.customWhen.${when}`) }))}
						/>
					</Field>

					{isLifecycleWhen(draft.when) ? (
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
							<div className="flex items-end">
								<p className="pb-1.5 text-[11px] leading-4 text-(--text-muted)">
									{draft.when === "onMatchEnd"
										? t("dummyBot.customMatchEndSnapshotNote")
										: t("dummyBot.customLifecycleNote")}
								</p>
							</div>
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
							<Field label={t("dummyBot.customLanguageLabel")}>
								<BotLanguageCombobox
									value={draft.language}
									onChange={(language) => setDraft((current) => ({ ...current, language }))}
									provider={provider}
									placeholder="ko-KR"
									inputClassName={fieldClass}
								/>
							</Field>
							<Field label={t("dummyBot.customMessageLabel")} className="col-span-2 sm:col-span-3">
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

					<div className="mt-2 flex items-center justify-between gap-3 pb-2">
						<div className="min-w-0">
							{customError && <p className="text-[11px] text-(--signal-neg)">{customError}</p>}
							{draft.channel === "direct" && (
								<p className="text-[11px] leading-4 text-(--text-muted)">
									{t("dummyBot.customDirectRequiresRelay")}
								</p>
							)}
						</div>
						<div className="flex shrink-0 items-center gap-2">
							{editingIndex !== null && (
								<button
									type="button"
									onClick={cancelEdit}
									className="flex h-8 items-center gap-1.5 rounded-[6px] border border-(--border) bg-(--control) px-3 text-[12px] font-medium text-(--text-primary) transition-colors hover:bg-(--surface-hover)"
								>
									<LuX className="h-3 w-3" />
									{t("common.cancel")}
								</button>
							)}
							<button
								type="button"
								onClick={submitCustomCommand}
								className="flex h-8 items-center gap-1.5 rounded-[6px] border border-(--accent-border) bg-(--accent-soft) px-3 text-[12px] font-medium text-(--accent-selected) transition-colors hover:bg-(--accent-soft-hover)"
							>
								{editingIndex === null ? <LuPlus className="h-3 w-3" /> : <LuPencil className="h-3 w-3" />}
								{editingIndex === null ? t("dummyBot.customAdd") : t("common.save")}
							</button>
						</div>
					</div>
				</div>
			</SectionCard>

			<SectionCard title={t("dummyBot.conversationTitle")} count={messages.length}>
				<p className="px-2.5 pb-1.5 text-[11px] text-(--text-muted)">{t("dummyBot.conversationDescription", { name: state?.displayName ?? t("dummyBot.fallbackName") })}</p>
				<div ref={transcriptRef} className="flex max-h-[48vh] flex-col gap-1.5 overflow-y-auto pr-1">
					{messages.length === 0 && <p className="px-3 py-6 text-center text-[11px] text-(--text-muted)">{t("dummyBot.empty")}</p>}
					{messages.map(message => <div key={message.id} className={`max-w-[80%] rounded-[8px] px-3 py-2 text-[12px] ${message.isSelf ? "self-end bg-(--accent-soft) text-(--accent-selected)" : "self-start bg-(--control) text-(--text-primary)"}`}><p className="whitespace-pre-wrap break-words">{message.body}</p></div>)}
				</div>
			</SectionCard>

			<SectionCard
				title={t("dummyBot.commandsTitle")}
				right={
					<button
						type="button"
						aria-expanded={referenceOpen}
						onClick={() => setReferenceOpen((open) => !open)}
						className="flex items-center gap-1 text-[11px] font-medium text-(--text-secondary) transition-colors hover:text-(--text-primary)"
					>
						{referenceOpen ? (
							<>
								<LuChevronDown className="h-3.5 w-3.5" aria-hidden="true" />
								{t("dummyBot.referenceHide")}
							</>
						) : (
							<>
								<LuChevronRight className="h-3.5 w-3.5" aria-hidden="true" />
								{t("dummyBot.referenceShow")}
							</>
						)}
					</button>
				}
			>
				{referenceOpen ? (
					<>
						<p className="px-2.5 py-2 text-[11px] leading-5 text-(--text-secondary)">{t("dummyBot.prefixNote")}</p>
						{/*
						 * The seven presence toggles are one word each — a full row apiece was
						 * seven lines of mostly whitespace. Paired into a grid they read as the
						 * lookup table they are, leaving the multi-line syntax blocks below to
						 * keep the room they actually need.
						 */}
						<div className="grid gap-x-6 gap-y-1 px-2.5 py-1.5 sm:grid-cols-2">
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
								<div key={syntax} className="readout gap-3 py-1">
									<span className="font-mono text-[12px] text-(--accent-selected)">{syntax}</span>
									<span aria-hidden="true" className="readout-leader" />
									<span className="text-[11px] text-(--text-secondary)">{t(`dummyBot.command.${key}`)}</span>
								</div>
							))}
						</div>

						{/*
						 * Spelled out rather than looped over key names: a static `t("…")` is
						 * what i18n extraction tooling can actually see.
						 */}
						<div className="border-t border-(--line) px-2.5 py-2">
							<p className="font-mono text-[12px] text-(--accent-selected)">{t("dummyBot.translateSyntax")}</p>
							<p className="mt-1 text-[11px] leading-5 text-(--text-secondary)">{t("dummyBot.translateDesc")}</p>
							<p className="mt-1 font-mono text-[11px] text-(--text-muted)">{t("dummyBot.translateExample")}</p>
						</div>
						<div className="border-t border-(--line) px-2.5 py-2">
							<p className="font-mono text-[12px] text-(--accent-selected)">{t("dummyBot.historySyntax")}</p>
							<p className="mt-1 text-[11px] leading-5 text-(--text-secondary)">{t("dummyBot.historyDesc")}</p>
							<p className="mt-1 font-mono text-[11px] text-(--text-muted)">{t("dummyBot.historyExample")}</p>
						</div>
						<div className="border-t border-(--line) px-2.5 py-2">
							<p className="font-mono text-[12px] text-(--accent-selected)">{t("dummyBot.asciiSyntax")}</p>
							<p className="mt-1 text-[11px] leading-5 text-(--text-secondary)">{t("dummyBot.asciiDesc")}</p>
							<p className="mt-1 font-mono text-[11px] text-(--text-muted)">{t("dummyBot.asciiExample")}</p>
						</div>
						<div className="border-t border-(--line) px-2.5 py-2">
							<p className="font-mono text-[12px] text-(--accent-selected)">{t("dummyBot.aiSyntax")}</p>
							<p className="mt-1 text-[11px] leading-5 text-(--text-secondary)">{t("dummyBot.aiDesc")}</p>
							<p className="mt-1 font-mono text-[11px] text-(--text-muted)">{t("dummyBot.aiExample")}</p>
						</div>
						<div className="border-t border-(--line) px-2.5 py-2">
							<p className="font-mono text-[12px] text-(--accent-selected)">{t("dummyBot.askSyntax")}</p>
							<p className="mt-1 text-[11px] leading-5 text-(--text-secondary)">{t("dummyBot.askDesc")}</p>
							<p className="mt-1 font-mono text-[11px] text-(--text-muted)">{t("dummyBot.askExample")}</p>
						</div>
						<div className="border-t border-(--line) px-2.5 py-2">
							<p className="font-mono text-[12px] text-(--accent-selected)">{t("dummyBot.dodgeSyntax")}</p>
							<p className="mt-1 text-[11px] leading-5 text-(--text-secondary)">{t("dummyBot.dodgeDesc")}</p>
						</div>
						{["who", "rr", "last", "met", "help", "partyJoin", "partyLeave", "codeCreate"].map((command) => (
							<div key={command} className="border-t border-(--line) px-2.5 py-2">
								<p className="font-mono text-[12px] text-(--accent-selected)">{t(`dummyBot.${command}Syntax`)}</p>
								<p className="mt-1 text-[11px] leading-5 text-(--text-secondary)">{t(`dummyBot.${command}Desc`)}</p>
							</div>
						))}
					</>
				) : (
					<p className="px-2.5 py-2 text-[11px] text-(--text-muted)">{t("dummyBot.prefixNote")}</p>
				)}
			</SectionCard>
		</div>
	</div>;
};

export default DummyBot;
