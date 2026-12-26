import { dateLocale } from "@/util/date-locale";
import { LoadingMark } from "@/components/loading";
import CustomButton from "@/components/button";
import { AiModelPicker } from "@/components/ai-model-picker";
import { AI_EFFORT_FEATURES, AI_EFFORTS, type AiProvider, type AiProviderSettings, type AiSettings, type AiReply, type ReasoningEffort } from "@/util/ai";
import { reportIpcError } from "@/util/ipc";
import { invoke } from "@tauri-apps/api/core";
import { useCallback, useEffect, useState } from "react";
import { toast } from "@/util/toast";
import { useTranslation } from "react-i18next";
import { FaGlobe, FaRocket, FaCode, FaChartBar, FaLanguage, FaKey, FaArrowUpRightFromSquare, FaCopy, FaCheck, FaEye, FaEyeSlash, FaBook, FaComments, FaGaugeHigh, FaListOl, FaUserSecret, FaTerminal, FaWindowMinimize } from "react-icons/fa6";
import { LuBot, LuBrain, LuCornerDownRight, LuGlobe, LuMonitor, LuALargeSmall, LuScaling, LuScrollText, LuSettings } from "react-icons/lu";
import { FontSetting, SizeSetting, TextSizeSetting } from "@/components/appearance-settings";
import { DisplaySetting } from "@/components/display-setting";
import { McpSettings } from "@/components/mcp-settings";
import { RemoteSettings } from "@/components/remote-settings";
import { MatchDbSettings } from "@/components/match-db-settings";
import { Switch } from "@/components/ui/switch";
import { PageHeader, PageTabs, pageBodyClass } from "@/components/section-card";
import { TabPanelContent } from "@/util/motion";
import { useConfiguredRoutes } from "@/components/router";
import SwaggerPage from "@/pages/SwaggerPage";
import McpDocsPage from "@/pages/McpDocsPage";
import { normalizeHiddenTabs, setTabHidden } from "@/util/navigation-tabs";
import {
	displayTranslationLanguage,
	getTranslationLanguages,
	normalizeTranslationSelection,
	switchTranslationProvider,
	type TranslationProvider,
} from "@/util/translation-languages";

/**
 * Settings is one topic at a time, like the Bot page: it used to be ten cards in
 * one scroll with a jump bar (missing AI agents), each card its own colour.
 * Updates (auto-update, beta) live on About.
 */
const SETTINGS_TABS = [
	["general", "settings.tabGeneral"],
	["chat", "settings.tabChat"],
	["game", "settings.tabGame"],
	["ai", "settings.tabAi"],
	["remote", "settings.tabRemote"],
	["advanced", "settings.tabAdvanced"],
] as const;

type SettingsTab = (typeof SETTINGS_TABS)[number][0];
const TAB_STORAGE_KEY = "valoutils.settings.tab";

/** The last tab is a per-viewer convenience; storage may be unavailable. */
const readStoredTab = (): SettingsTab => {
	try {
		const stored = localStorage.getItem(TAB_STORAGE_KEY);
		return SETTINGS_TABS.some(([id]) => id === stored) ? (stored as SettingsTab) : "general";
	} catch {
		return "general";
	}
};

const LANGUAGES = [
	{ code: "en", label: "EN", name: "English" },
	{ code: "ko", label: "한국어", name: "Korean" },
	{ code: "zh-TW", label: "繁中", name: "Traditional Chinese" },
];

/** Keep in step with `pacing_for` in src-tauri/src/riot/rate_gate.rs. */
type RiotRequestPacing = "fast" | "balanced" | "safe";

const CERT_OPTIONS: { id: AppConfig["presenceCert"]; host: string }[] = [
	{ id: "deceive", host: "deceive-localhost.molenzwiebel.xyz" },
	{ id: "valoutils", host: "valoutils-localhost.windowsed.me" },
];

type AppConfig = AiSettings & {
	autoUpdate: boolean;
	betaUpdates: boolean;
	saveMatchChatHistory: boolean;
	openDevTools: boolean;
	presenceEnabled: boolean;
	presenceMode: "online" | "offline" | "mobile";
	presenceStartup: "online" | "offline" | "mobile" | "last";
	presenceMucEnabled: boolean;
	presenceCert: "deceive" | "valoutils";
	translatorProvider: TranslationProvider;
	translatorSourceLanguage: string;
	translatorTargetLanguage: string;
	deeplApiKey: string;
	autoTranslateChat: boolean;
	hiddenTabs: string[];
	showLogsTab: boolean;
	riotRequestPacing: RiotRequestPacing;
	recentMatchCount: number;
	showPregameEnemies: boolean;
	closeToTray: boolean;
	riotLaunchArgs: string;
};

const PACING_OPTIONS: RiotRequestPacing[] = ["fast", "balanced", "safe"];

/** Mirrors RECENT_MATCH_COUNT_MAX in src-tauri/src/commands/live.rs. */
const RECENT_MATCH_MIN = 1;
const RECENT_MATCH_MAX = 10;

/** The backend clamps this too; doing it here keeps the box from showing a
 *  number that was never saved. */
const clampRecentMatchCount = (value: number | string): number => {
	const parsed = Math.trunc(Number(value));
	if (!Number.isFinite(parsed) || parsed < RECENT_MATCH_MIN) return RECENT_MATCH_MIN;
	return Math.min(RECENT_MATCH_MAX, parsed);
};

const Toggle = ({
	checked,
	onChange,
	disabled = false,
	label,
}: {
	checked: boolean;
	onChange: (v: boolean) => void;
	disabled?: boolean;
	label?: string;
}) => <Switch checked={checked} onCheckedChange={onChange} disabled={disabled} aria-label={label} />;

type SettingRowProps = {
	icon: React.ReactNode;
	label: string;
	description: string;
	badge?: string;
	right: React.ReactNode;
};

const SettingRow = ({ icon, label, description, badge, right }: SettingRowProps) => (
	<div className="flex items-center justify-between gap-4 py-2.5 border-b border-(--line) last:border-0">
		<div className="flex items-start gap-3 min-w-0">
			<div className="text-(--text-muted) mt-0.5 shrink-0 text-[13px]">{icon}</div>
			<div className="min-w-0">
				<div className="flex items-center gap-2">
					<p className="text-[12px] font-medium text-(--text-primary)">{label}</p>
					{badge && (
						<span className="text-[10px] font-medium px-1.5 py-0.5 rounded-[5px] bg-(--accent-soft) text-(--accent-selected)">
							{badge}
						</span>
					)}
				</div>
				<p className="text-[11px] text-(--text-muted) mt-0.5">{description}</p>
			</div>
		</div>
		<div className="shrink-0">{right}</div>
	</div>
);

const aiControlClass = "h-7 w-56 rounded-[6px] border border-(--border) bg-(--control) px-2 text-[12px] text-(--text-primary)";

/** Reasoning effort, and the user agent for a compatible endpoint. */
const AiRequestOptions = ({ provider, settings, onChange }: {
	provider: Exclude<AiProvider, "none">;
	settings: AiProviderSettings | undefined;
	onChange: (change: Partial<AiProviderSettings>) => void;
}) => {
	const { t } = useTranslation();
	return (
		<>
			<SettingRow icon={<LuBrain />} label={t("ai.effort")} description={t("ai.effortDesc")} right={
				<select aria-label={t("ai.effort")} value={settings?.reasoningEffort ?? ""} className={aiControlClass} onChange={event => {
					const effort = event.target.value as ReasoningEffort | "";
					onChange({ reasoningEffort: effort });
					invoke("analytics_track", { args: ["ai:effort_change", JSON.stringify({ provider, effort: effort || "auto" })] }).catch(reportIpcError);
				}}>
					<option value="">{t("ai.efforts.auto")}</option>
					{AI_EFFORTS[provider].map(effort => <option key={effort} value={effort}>{t(`ai.efforts.${effort}`)}</option>)}
				</select>
			} />
			{AI_EFFORT_FEATURES.map(feature => (
				<SettingRow key={feature} icon={<LuCornerDownRight />} label={t(`ai.effortFeatures.${feature}`)} description={t(`ai.effortFeatures.${feature}Desc`)} right={
					<select aria-label={`${t("ai.effort")}: ${t(`ai.effortFeatures.${feature}`)}`} value={settings?.featureEfforts?.[feature] ?? ""} className={aiControlClass} onChange={event => {
						const effort = event.target.value as ReasoningEffort | "auto" | "";
						onChange({ featureEfforts: { ...settings?.featureEfforts, [feature]: effort } });
						invoke("analytics_track", { args: ["ai:effort_change", JSON.stringify({ provider, feature, effort: effort || "same" })] }).catch(reportIpcError);
					}}>
						<option value="">{t("ai.efforts.same")}</option>
						<option value="auto">{t("ai.efforts.auto")}</option>
						{AI_EFFORTS[provider].map(effort => <option key={effort} value={effort}>{t(`ai.efforts.${effort}`)}</option>)}
					</select>
				} />
			))}
			{provider === "compatible" && (
				<SettingRow icon={<LuGlobe />} label={t("ai.userAgent")} description={t("ai.userAgentDesc")} right={
					// Headers only carry plain ASCII, so anything else isn't typed in at all.
					<input aria-label={t("ai.userAgent")} spellCheck={false} maxLength={200} value={settings?.userAgent ?? ""} placeholder="ValoUtils" className={aiControlClass}
						onChange={event => onChange({ userAgent: event.target.value.replace(/[^ -~]/g, "") })} />
				} />
			)}
		</>
	);
};

/** A titled group of rows: small heading over one card, the same everywhere. */
const SettingsGroup = ({ title, children }: { title: string; children: React.ReactNode }) => (
	<section className="flex flex-col gap-1.5">
		<h2 className="px-1 text-[11px] font-semibold uppercase tracking-[0.08em] text-(--text-muted)">{title}</h2>
		<div className="rounded-[10px] border border-(--line) bg-(--surface) px-3.5">{children}</div>
	</section>
);

const Settings = () => {
	const { t, i18n } = useTranslation();
	const configuredRoutes = useConfiguredRoutes();
	// Settings cannot be hidden, and Logs is not on the rail to begin with — it
	// has its own toggle below, and the brand mark opens it either way.
	const configurableRoutes = configuredRoutes.filter(
		(route) => route.id !== "settings" && route.id !== "logs",
	);
	const [currentLang, setCurrentLang] = useState(i18n.language);
	const [clientPort, setClientPort] = useState<number | null>(null);
	const [clientPassword, setClientPassword] = useState<string | null>(null);
	const [copied, setCopied] = useState<string | null>(null);
	const [revealPassword, setRevealPassword] = useState(false);
	const [certImporting, setCertImporting] = useState(false);
	const [startupEnabled, setStartupEnabled] = useState<boolean | null>(null);
	const [startupSaving, setStartupSaving] = useState(false);
	const [historySaving, setHistorySaving] = useState(false);
	const [view, setView] = useState<"settings" | "api-reference" | "mcp-docs">("settings");
	const [appConfig, setAppConfig] = useState<AppConfig>({
		aiProvider: "none",
        aiProviders: {},
		autoUpdate: true,
		betaUpdates: false,
		saveMatchChatHistory: false,
		openDevTools: false,
		presenceEnabled: true,
		presenceMode: "online",
		presenceStartup: "last",
		presenceMucEnabled: true,
		presenceCert: "deceive",
		translatorProvider: "google",
		translatorSourceLanguage: "auto",
		translatorTargetLanguage: "en",
		deeplApiKey: "",
		autoTranslateChat: false,
		hiddenTabs: [],
		showLogsTab: false,
		riotRequestPacing: "balanced",
		recentMatchCount: 5,
		showPregameEnemies: true,
		closeToTray: true,
		riotLaunchArgs: "",
	});
	const [analytics, setAnalytics] = useState(() => localStorage.getItem("valoutils-analytics") !== "false");

	const onStartup = useCallback((message: any) => {
			setStartupSaving(false);
			try {
				const response = message as { success: boolean; enabled?: boolean };
				if (!response.success || typeof response.enabled !== "boolean") {
					throw new Error("Startup request failed");
				}
				setStartupEnabled(response.enabled);
			} catch {
				toast.error(t("settings.openAtStartupError"));
			}
		}, [t]);

	useEffect(() => {
		let active = true;

		invoke<any>("startup_get").then(reply => { if (active) onStartup(reply); }).catch(error => { if (active) onStartup({ success: false, error: String(error) }); });

		return () => { active = false; };
}, [onStartup]);

	useEffect(() => {
const onConfigLoaded = (msg: any) => {

			try {
				const config = msg as Partial<AppConfig>;
				const translation = normalizeTranslationSelection({
					provider: config.translatorProvider,
					sourceLanguage: config.translatorSourceLanguage,
					targetLanguage: config.translatorTargetLanguage,
				});
				setAppConfig((current) => ({
					...current,
					...config,
					translatorProvider: translation.provider,
					translatorSourceLanguage: translation.sourceLanguage,
					translatorTargetLanguage: translation.targetLanguage,
					hiddenTabs: normalizeHiddenTabs(config.hiddenTabs),
					// The backend clamps what it uses; the box must not show a
					// wider window than the one actually being fetched.
					recentMatchCount: clampRecentMatchCount(config.recentMatchCount ?? 5),
					riotRequestPacing: PACING_OPTIONS.includes(
						config.riotRequestPacing as RiotRequestPacing,
					)
						? (config.riotRequestPacing as RiotRequestPacing)
						: "balanced",
				}));
				for (const [key, value] of Object.entries({
					translatorProvider: translation.provider,
					translatorSourceLanguage: translation.sourceLanguage,
					translatorTargetLanguage: translation.targetLanguage,
				})) {
					if (config[key as keyof AppConfig] !== value) {
						invoke("config_set", { args: [key, value] }).catch(reportIpcError);
					}
				}
			} catch {
				setAppConfig((current) => ({ ...current, hiddenTabs: [] }));
			}
		};

		let active = true;

		invoke<any>("config_get_all").then(reply => { if (active) onConfigLoaded(reply); }).catch(error => { if (active) onConfigLoaded({ success: false, error: String(error) }); });

		return () => { active = false; };
}, []);

	useEffect(() => {
const applyClientInfo = (msg: any) => {

			try {
				const info = msg;
				if (info?.port) setClientPort(info.port);
				if (info?.password) setClientPassword(info.password);
			} catch { /* ignore */ }
		};

		let active = true;

		invoke<any>("client_info_get").then(reply => { if (active) applyClientInfo(reply); }).catch(error => { if (active) applyClientInfo({ success: false, error: String(error) }); });

		return () => { active = false; };
}, []);

	const changeLang = (code: string) => {
		i18n.changeLanguage(code);
		localStorage.setItem("valoutils-lang", code);
		setCurrentLang(code);
	};

	const setConfig = (key: string, value: boolean | number | string | string[] | AiSettings["aiProviders"]) => {
		invoke("config_set", { args: [key, value] }).catch(reportIpcError);
		setAppConfig((prev) => ({ ...prev, [key]: value }));
		window.dispatchEvent(
			new CustomEvent("valoutils:config-changed", { detail: { key, value } }),
		);
	};

	const setConfigs = (values: Partial<AppConfig>) => {
		for (const [key, value] of Object.entries(values)) {
			invoke("config_set", { args: [key, value] }).catch(reportIpcError);
			window.dispatchEvent(
				new CustomEvent("valoutils:config-changed", {
					detail: { key, value },
				}),
			);
		}
		setAppConfig((previous) => ({ ...previous, ...values }));
	};

	const changeTranslatorProvider = (provider: TranslationProvider) => {
		const next = switchTranslationProvider(
			{
				provider: appConfig.translatorProvider,
				sourceLanguage: appConfig.translatorSourceLanguage,
				targetLanguage: appConfig.translatorTargetLanguage,
			},
			provider,
		);
		setConfigs({
			translatorProvider: next.provider,
			translatorSourceLanguage: next.sourceLanguage,
			translatorTargetLanguage: next.targetLanguage,
		});
	};

	const setRouteHidden = (routeId: string, hidden: boolean) => {
		const nextHiddenTabs = setTabHidden(appConfig.hiddenTabs, routeId, hidden);
		setConfig("hiddenTabs", nextHiddenTabs);
	};

	const setAnalyticsOpt = (enabled: boolean) => {
		localStorage.setItem("valoutils-analytics", String(enabled));
		setAnalytics(enabled);
	};

	const setPresence = (action: string, value?: boolean | string) => {
		invoke("presence_status_set", { args: [action, ...(value === undefined ? [] : [value])] }).catch(reportIpcError);
		setAppConfig(prev => ({
			...prev,
			...(action === "enable" ? { presenceEnabled: true } : {}),
			...(action === "disable" ? { presenceEnabled: false } : {}),
			...(action === "muc" ? { presenceMucEnabled: Boolean(value) } : {}),
			...(action === "startup" ? { presenceStartup: value as AppConfig["presenceStartup"] } : {}),
			...(action === "cert" ? { presenceCert: value as AppConfig["presenceCert"] } : {}),
			...(["online", "offline", "mobile"].includes(action) ? { presenceEnabled: true, presenceMode: action as AppConfig["presenceMode"] } : {}),
		}));
	};

    const importChatCert = async () => {
        setCertImporting(true);
        try {
            const data = await invoke<{ success: boolean; cancelled?: boolean; error?: string; expiresAt?: number }>("presence_cert_import", { args: [appConfig.presenceCert] });
            if (!data.success && !data.cancelled) throw new Error(data.error || t("settings.pfxFailed"));
            if (data.success && data.expiresAt) toast.info(t("settings.pfxImported", { date: new Date(data.expiresAt * 1000).toLocaleDateString(dateLocale(), { dateStyle: "medium" }) }));
        } finally { setCertImporting(false); }
    };

	const [tab, setTab] = useState<SettingsTab>(readStoredTab);
	const [instantTab, setInstantTab] = useState(false);
	const chooseTab = (next: SettingsTab) => {
		setTab(next);
		try {
			localStorage.setItem(TAB_STORAGE_KEY, next);
		} catch {
			/* Remembering the tab is a convenience. */
		}
	};
	const tabIndex = SETTINGS_TABS.findIndex(([id]) => id === tab);

	if (view === "api-reference") return <SwaggerPage onBack={() => setView("settings")} />;
	if (view === "mcp-docs") return <McpDocsPage onBack={() => setView("settings")} />;

	return (
		<div className="h-full flex flex-col animate-fade-in">
			<PageHeader
				icon={<LuSettings className="text-lg" />}
				title={t("settings.title")}
				tabs={
					<PageTabs
						label={t("settings.title")}
						tabs={SETTINGS_TABS.map(([id, key]) => ({ id, label: t(key) }))}
						value={tab}
						onChange={chooseTab}
						onInputModality={(modality) => setInstantTab(modality === "keyboard")}
					/>
				}
			/>

			<div className={pageBodyClass}>
			<TabPanelContent
				activeKey={tab}
				index={tabIndex}
				instant={instantTab}
				className="mx-auto flex w-full max-w-3xl flex-col gap-5"
			>
			<div data-settings-tab={tab} className="flex w-full flex-col gap-5">
			{tab === "general" && (
				<>
				<SettingsGroup title={t("settings.groupLanguage")}>
				<SettingRow
					icon={<FaGlobe />}
					label={t("settings.language")}
					description={t("settings.languageDesc")}
					right={
						<div className="flex gap-2">
							{LANGUAGES.map((lang) => (
								<button
									key={lang.code}
									onClick={() => changeLang(lang.code)}
									title={lang.name}
									className={`px-2.5 py-1 rounded-[5px] text-[11px] font-medium transition-[background-color,border-color,color] duration-150 ${
										currentLang === lang.code
											? "bg-(--accent-soft) text-(--accent-selected) border border-(--accent-border)"
											: "text-(--text-secondary) hover:text-(--text-primary) border border-(--border) hover:bg-(--surface-hover)"
									}`}
								>
									{lang.label}
								</button>
							))}
						</div>
					}
				/>
				</SettingsGroup>
				<SettingsGroup title={t("settings.groupAppearance")}>
				<FontSetting />
				<SettingRow icon={<LuALargeSmall />} label={t("settings.textSize")} description={t("settings.textSizeDesc")} right={<TextSizeSetting />} />
				<SettingRow icon={<LuScaling />} label={t("settings.size")} description={t("settings.sizeDesc")} right={<SizeSetting />} />
				</SettingsGroup>
				<SettingsGroup title={t("settings.groupWindow")}>
				<SettingRow
					icon={<FaRocket />}
					label={t("settings.openAtStartup")}
					description={t("settings.openAtStartupDesc")}
					right={
						<Toggle
							label={t("settings.openAtStartup")}
							checked={startupEnabled === true}
							disabled={startupEnabled === null || startupSaving}
							onChange={(enabled) => {
								setStartupSaving(true);
								invoke<any>("startup_set", { args: [enabled] }).then(onStartup).catch(error => onStartup({ success: false, error: String(error) }));
							}}
						/>
					}
				/>
				<SettingRow
					icon={<LuMonitor />}
					label={t("settings.openOnDisplay")}
					description={t("settings.openOnDisplayDesc")}
					right={<DisplaySetting />}
				/>
				<SettingRow icon={<FaWindowMinimize />} label={t("settings.closeToTray")} description={t("settings.closeToTrayDesc")}
					right={<Toggle label={t("settings.closeToTray")} checked={appConfig.closeToTray !== false}
						onChange={enabled => {
							setConfig("closeToTray", enabled);
							invoke("analytics_track", {args: ["app:close-to-tray", JSON.stringify({enabled})]}).catch(reportIpcError);
						}} />} />
				</SettingsGroup>
				<SettingsGroup title={t("settings.groupSidebar")}>
				{/* One checklist instead of a "Hide X tab" switch per page. */}
				<div className="border-b border-(--line) py-3">
					<div className="flex items-start gap-3">
						<div className="mt-0.5 shrink-0 text-[13px] text-(--text-muted)"><FaEyeSlash /></div>
						<div className="min-w-0">
							<p className="text-[12px] font-medium text-(--text-primary)">{t("settings.showTabs")}</p>
							<p className="mt-0.5 text-[11px] text-(--text-muted)">{t("settings.showTabsDesc")}</p>
						</div>
					</div>
					<div className="mt-2.5 flex flex-wrap gap-1.5 pl-7">
						{configurableRoutes.map((route) => {
							const shown = !appConfig.hiddenTabs.includes(route.id);
							return (
								<button
									key={route.id}
									type="button"
									aria-pressed={shown}
									data-tab-toggle={route.id}
									onClick={() => setRouteHidden(route.id, shown)}
									className={`flex h-7 items-center gap-1.5 rounded-[6px] border px-2.5 text-[11px] font-medium transition-colors [&_svg]:size-3.5 ${
										shown
											? "border-(--accent-border) bg-(--accent-soft) text-(--text-primary)"
											: "border-(--border) bg-transparent text-(--text-muted) hover:text-(--text-secondary)"
									}`}
								>
									{shown ? <FaCheck aria-hidden="true" className="text-(--accent-selected)" /> : <span aria-hidden="true" className="opacity-60">{route.icon}</span>}
									{t(route.title)}
								</button>
							);
						})}
					</div>
				</div>
						<SettingRow
							icon={<LuScrollText />}
							label={t("settings.showLogsTab")}
							description={t("settings.showLogsTabDesc")}
							right={
								<Toggle
									checked={appConfig.showLogsTab}
									onChange={(shown) => setConfig("showLogsTab", shown)}
								/>
							}
						/>
				</SettingsGroup>
				<SettingsGroup title={t("settings.groupPrivacy")}>
				<SettingRow
					icon={<FaChartBar />}
					label={t("settings.analyticsToggle")}
					description={t("settings.analyticsDesc")}
					right={
						<Toggle checked={analytics} onChange={setAnalyticsOpt} />
					}
				/>
				</SettingsGroup>
				<p className="px-1 text-[11px] text-(--text-muted)">{t("settings.updatesMovedHint")}</p>
				</>
			)}

			{tab === "chat" && (
				<>
				<SettingsGroup title={t("settings.sectionTranslation")}>
				<SettingRow
					icon={<FaLanguage />}
					label={t("settings.translatorProvider")}
					description={appConfig.aiProvider === "none" ? t("ai.translationHint") : t("settings.translatorProviderDesc")}
					right={
						<div className="flex gap-2">
							{(["google", "deepl", "ai"] as const).map((provider) => (
								<button
									key={provider === "ai" ? t("ai.label") : provider}
									onClick={() => changeTranslatorProvider(provider)}
									className={`px-2.5 py-1 rounded-[5px] text-[11px] font-medium uppercase transition-[background-color,border-color,color] duration-150 ${
										appConfig.translatorProvider === provider
											? "bg-(--accent-soft) text-(--accent-selected) border border-(--accent-border)"
											: "text-(--text-secondary) hover:text-(--text-primary) border border-(--border) hover:bg-(--surface-hover)"
									}`}
								>
									{provider === "ai" ? t("ai.label") : provider}
								</button>
							))}
						</div>
					}
				/>
				<SettingRow
					icon={<FaGlobe />}
					label={t("settings.translationLanguages")}
					description={t("settings.translationLanguagesDesc")}
					right={
						<div className="flex flex-wrap items-center justify-end gap-2 max-w-[32rem]">
							<select
								aria-label={t("settings.translationFrom")}
								value={appConfig.translatorSourceLanguage}
								onChange={(event) =>
									setConfig("translatorSourceLanguage", event.target.value)
								}
								className="max-w-48 h-7 px-2 rounded-[6px] border border-(--border) bg-(--control) text-[12px] text-(--text-primary) outline-none focus:border-(--accent) focus:shadow-[0_0_0_2px_var(--accent-soft)]"
							>
								<option value="auto">{t("settings.translationAuto")}</option>
								{getTranslationLanguages(
									appConfig.translatorProvider,
									"source",
								).map((language) => (
									<option key={language.code} value={language.code}>
										{displayTranslationLanguage(language, i18n.language)}
									</option>
								))}
							</select>
							<span aria-hidden="true" className="text-gray-500">→</span>
							<select
								aria-label={t("settings.translationTo")}
								value={appConfig.translatorTargetLanguage}
								onChange={(event) =>
									setConfig("translatorTargetLanguage", event.target.value)
								}
								className="max-w-48 h-7 px-2 rounded-[6px] border border-(--border) bg-(--control) text-[12px] text-(--text-primary) outline-none focus:border-(--accent) focus:shadow-[0_0_0_2px_var(--accent-soft)]"
							>
								{getTranslationLanguages(
									appConfig.translatorProvider,
									"target",
								).map((language) => (
									<option key={language.code} value={language.code}>
										{displayTranslationLanguage(language, i18n.language)}
									</option>
								))}
							</select>
						</div>
					}
				/>

				<SettingRow
					icon={<FaComments />}
					label={t("settings.autoTranslate")}
					description={t("settings.autoTranslateDesc")}
					right={
						<Toggle
							label={t("settings.autoTranslate")}
							checked={appConfig.autoTranslateChat}
							onChange={(enabled) => {
								setConfig("autoTranslateChat", enabled);
								invoke("analytics_track", { args: ["chat:auto-translate", JSON.stringify({ enabled })] }).catch(reportIpcError);
							}}
						/>
					}
				/>
				<SettingRow
					icon={<FaKey />}
					label={t("settings.deeplApiKey")}
					description={t("settings.deeplApiKeyDesc")}
					right={
						<input
							type="password"
							value={appConfig.deeplApiKey}
							onChange={(event) => setConfig("deeplApiKey", event.target.value)}
							className="w-56 h-7 px-2 rounded-[6px] border border-(--border) bg-(--control) text-[12px] text-(--text-primary) outline-none placeholder:text-(--text-muted) focus:border-(--accent) focus:shadow-[0_0_0_2px_var(--accent-soft)]"
							placeholder="DeepL key"
						/>
					}
				/>
				</SettingsGroup>
				<SettingsGroup title={t("settings.groupMatchChat")}>
				<SettingRow icon={<FaComments />} label={t("settings.saveMatchChatHistory")} description={t("settings.saveMatchChatHistoryDesc")}
					right={<Toggle label={t("settings.saveMatchChatHistory")} checked={appConfig.saveMatchChatHistory} disabled={historySaving}
						onChange={async enabled => {
							setHistorySaving(true);
							try {
								const reply = await invoke<{success: boolean; error?: string}>("config_set", {args: ["saveMatchChatHistory", enabled]});
								if (!reply.success) throw new Error(reply.error || t("chat.historyFailed"));
								setAppConfig(current => ({...current, saveMatchChatHistory: enabled}));
								window.dispatchEvent(new CustomEvent("valoutils:config-changed", {detail: {key: "saveMatchChatHistory", value: enabled}}));
								invoke("analytics_track", {args: ["chat:history-save", JSON.stringify({enabled})]}).catch(reportIpcError);
							} catch (error) { reportIpcError(error); }
							finally { setHistorySaving(false); }
						}} />} />
				<SettingRow icon={<FaComments />} label={t("settings.clearMatchChatHistory")} description={t("settings.clearMatchChatHistoryDesc")}
					right={<CustomButton onClickLoading={async () => {
						const reply = await invoke<{success: boolean; error?: string}>("chat_saved_history_clear");
						// Clear also stops capture, even if deleting the file failed.
						const config = await invoke<Partial<AppConfig>>("config_get_all");
						setAppConfig(current => ({...current, saveMatchChatHistory: config.saveMatchChatHistory === true}));
						if (!reply.success) throw reply.error || t("chat.historyFailed");
						invoke("analytics_track", {args: ["chat:history-clear"]}).catch(reportIpcError);
						toast.success(t("settings.matchChatHistoryCleared"));
					}}>{t("settings.clearMatchChatHistory")}</CustomButton>} />
				</SettingsGroup>
				<SettingsGroup title={t("settings.groupPresence")}>
				<SettingRow
					icon={<LuBot />}
					label={t("settings.presenceMasking")}
					description={t("settings.presenceMaskingDesc")}
					right={<Toggle label={t("settings.presenceMasking")} checked={appConfig.presenceEnabled} onChange={v => setPresence(v ? "enable" : "disable")} />}
				/>
				<SettingRow
					icon={<LuBot />}
					label={t("settings.lobbyForwarding")}
					description={t("settings.lobbyForwardingDesc")}
					right={<Toggle label={t("settings.lobbyForwarding")} checked={appConfig.presenceMucEnabled} onChange={v => setPresence("muc", v)} />}
				/>
				<SettingRow
					icon={<LuBot />}
					label={t("settings.startupPresence")}
					description={t("settings.startupPresenceDesc")}
					right={
						<select
							aria-label={t("settings.startupPresence")}
							value={appConfig.presenceStartup}
							onChange={event => setPresence("startup", event.target.value)}
							className="h-7 rounded-[6px] border border-(--border) bg-(--control) px-2 text-[11px] text-(--text-primary) outline-none focus:border-(--accent) focus:shadow-[0_0_0_2px_var(--accent-soft)]"
						>
							{(["last", "online", "offline", "mobile"] as const).map(option => (
								<option key={option} value={option}>{t(`settings.startupPresence_${option}`)}</option>
							))}
						</select>
					}
				/>
				</SettingsGroup>
				</>
			)}

			{tab === "game" && (
				<>
				<SettingsGroup title={t("settings.groupRequests")}>
						<SettingRow
							icon={<FaGaugeHigh />}
							label={t("settings.requestPacing")}
							description={t("settings.requestPacingDesc")}
							right={
								<select
									aria-label={t("settings.requestPacing")}
									value={appConfig.riotRequestPacing}
									onChange={(event) =>
										setConfig("riotRequestPacing", event.target.value)
									}
									className="w-40 h-7 px-2 rounded-[6px] border border-(--border) bg-(--control) text-[12px] text-(--text-primary) outline-none focus:border-(--accent) focus:shadow-[0_0_0_2px_var(--accent-soft)]"
								>
									{PACING_OPTIONS.map((option) => (
										<option key={option} value={option}>
											{t(`settings.requestPacing_${option}`)}
										</option>
									))}
								</select>
							}
						/>

						<SettingRow
							icon={<FaListOl />}
							label={t("settings.recentMatchCount")}
							description={t("settings.recentMatchCountDesc", {
								max: RECENT_MATCH_MAX,
							})}
							right={
								<input
									type="number"
									min={RECENT_MATCH_MIN}
									max={RECENT_MATCH_MAX}
									value={appConfig.recentMatchCount}
									// Typing "1" on the way to "10" must not save a 1, so the
									// box tracks what is typed and only the settled value is
									// clamped and stored.
									onChange={(event) =>
										setAppConfig((current) => ({
											...current,
											recentMatchCount: Number(event.target.value),
										}))
									}
									onBlur={(event) =>
										setConfig(
											"recentMatchCount",
											clampRecentMatchCount(event.target.value),
										)
									}
									className="w-20 h-7 px-2 rounded-[6px] border border-(--border) bg-(--control) text-[12px] font-mono text-(--text-primary) outline-none focus:border-(--accent) focus:shadow-[0_0_0_2px_var(--accent-soft)]"
								/>
							}
						/>
				</SettingsGroup>
				<SettingsGroup title={t("settings.groupLaunch")}>
						<SettingRow
							icon={<FaTerminal />}
							label={t("settings.launchArgs")}
							description={t("settings.launchArgsDesc")}
							right={
								<input
									type="text"
									spellCheck={false}
									aria-label={t("settings.launchArgs")}
									placeholder="--launch-patchline=pbe"
									value={appConfig.riotLaunchArgs}
									// Saved when the box loses focus, not on every keystroke.
									onChange={(event) =>
										setAppConfig((current) => ({ ...current, riotLaunchArgs: event.target.value }))
									}
									onBlur={(event) => {
										const value = event.target.value.trim();
										setConfig("riotLaunchArgs", value);
										invoke("analytics_track", { args: ["riot_launch:args-set", JSON.stringify({ set: value.length > 0 })] }).catch(reportIpcError);
									}}
									className="w-56 h-7 px-2 rounded-[6px] border border-(--border) bg-(--control) text-[12px] font-mono text-(--text-primary) outline-none placeholder:text-(--text-muted) focus:border-(--accent) focus:shadow-[0_0_0_2px_var(--accent-soft)]"
								/>
							}
						/>

						<SettingRow
							icon={<FaUserSecret />}
							label={t("settings.showPregameEnemies")}
							description={t("settings.showPregameEnemiesDesc")}
							right={
								<Toggle
									label={t("settings.showPregameEnemies")}
									checked={appConfig.showPregameEnemies}
									onChange={(enabled) => {
										setConfig("showPregameEnemies", enabled);
										invoke("analytics_track", { args: ["live_game:pregame-enemies", JSON.stringify({ enabled })] }).catch(reportIpcError);
									}}
								/>
							}
						/>
				</SettingsGroup>
				</>
			)}

			{tab === "ai" && (
				<>
				<SettingsGroup title={t("ai.section")}>
                        <SettingRow icon={<LuBot />} label={t("ai.provider")} description="" right={
                            <select aria-label={t("ai.provider")} value={appConfig.aiProvider} className="h-7 max-w-56 rounded-[6px] border border-(--border) bg-(--control) px-2 text-[12px] text-(--text-primary)" onChange={event => {
                                const provider = event.target.value as AiProvider;
                                setConfig("aiProvider", provider);
                                invoke("analytics_track", {args:["ai:provider_change", JSON.stringify({ provider })]}).catch(reportIpcError);
                            }}>
                                {(["none", "anthropic", "openai", "gemini", "compatible"] as const).map(provider => <option key={provider} value={provider}>{t(`ai.providers.${provider}`)}</option>)}
                            </select>
                        } />
                        {appConfig.aiProvider !== "none" && <>
                            {(["apiKey", "model", ...(appConfig.aiProvider === "compatible" ? ["baseUrl"] : [])] as Array<"apiKey" | "model" | "baseUrl">).map(field => <SettingRow key={field} icon={<FaKey />} label={t(`ai.${field}`)} description="" right={
                                field === "model" ? <AiModelPicker provider={appConfig.aiProvider as Exclude<AiProvider, "none">} settings={appConfig.aiProviders[appConfig.aiProvider as Exclude<AiProvider, "none">] ?? { apiKey: "", model: "" }} onChange={model => {
                                    const provider = appConfig.aiProvider as Exclude<AiProvider, "none">;
                                    setConfig("aiProviders", { ...appConfig.aiProviders, [provider]: { apiKey: "", ...appConfig.aiProviders[provider], model } });
                                }} /> : <input aria-label={t(`ai.${field}`)} type={field === "apiKey" ? "password" : "text"} value={appConfig.aiProviders[appConfig.aiProvider as Exclude<AiProvider, "none">]?.[field] ?? ""} placeholder={field === "baseUrl" ? "http://localhost:11434/v1" : ""} className="h-7 w-56 rounded-[6px] border border-(--border) bg-(--control) px-2 text-[12px] text-(--text-primary)" onChange={event => {
                                    const provider = appConfig.aiProvider as Exclude<AiProvider, "none">;
                                    setConfig("aiProviders", { ...appConfig.aiProviders, [provider]: { apiKey: "", model: "", ...appConfig.aiProviders[provider], [field]: event.target.value } });
                                }} />
                            } />)}
                            <AiRequestOptions provider={appConfig.aiProvider} settings={appConfig.aiProviders[appConfig.aiProvider]} onChange={change => {
                                const provider = appConfig.aiProvider as Exclude<AiProvider, "none">;
                                setConfig("aiProviders", { ...appConfig.aiProviders, [provider]: { apiKey: "", model: "", ...appConfig.aiProviders[provider], ...change } });
                            }} />
                            <SettingRow icon={<LuBot />} label={t("ai.test")} description="" right={<CustomButton onClickLoading={async () => {
                                invoke("analytics_track", {args:["ai:test"]}).catch(reportIpcError);
                                let reply: AiReply;
                                try { reply = await invoke<AiReply>("ai_test"); } catch { throw t("ai.errors.unavailable"); }
                                if (!reply.success) throw t(`ai.errors.${reply.code}`, {defaultValue:t("ai.errors.unavailable")});
                                const connected = t("ai.testSuccess", {provider: t(`ai.providers.${reply.provider}`), model:reply.model});
                                if (reply.refusedEfforts?.length) toast.warning(connected, { description: t("ai.effortRefused", { levels: reply.refusedEfforts.map(effort => t(`ai.efforts.${effort}`)).join(", ") }) });
                                else toast.success(connected);
                            }}>{t("ai.test")}</CustomButton>} />
                        </>}
                        <p className="py-2 text-[11px] text-(--text-muted)">{t("ai.privacy")}</p>
				</SettingsGroup>
				<McpSettings onOpenDocs={() => setView("mcp-docs")} />
				</>
			)}

			{tab === "remote" && <RemoteSettings />}

			{tab === "advanced" && (
				<>
				<SettingsGroup title={t("settings.groupRelay")}>
				<SettingRow
					icon={<LuBot />}
					label={t("settings.chatCertificate")}
					description={t("settings.chatCertificateDesc", { host: CERT_OPTIONS.find(option => option.id === appConfig.presenceCert)?.host ?? appConfig.presenceCert })}
					right={
						<div className="flex items-center gap-2">
							<select
								aria-label={t("settings.chatCertificate")}
								value={appConfig.presenceCert}
								onChange={event => setPresence("cert", event.target.value)}
								className="h-7 rounded-[6px] border border-(--border) bg-(--control) px-2 text-[11px] text-(--text-primary) outline-none focus:border-(--accent) focus:shadow-[0_0_0_2px_var(--accent-soft)]"
							>
								{CERT_OPTIONS.map(option => (
									<option key={option.id} value={option.id}>{option.host}</option>
								))}
							</select>
							<button
								onClick={() => importChatCert().catch(error => toast.error(error instanceof Error ? error.message : String(error)))}
								disabled={certImporting}
								className="h-7 rounded-[6px] border border-(--border) bg-(--control) px-3 text-[11px] font-medium text-(--text-primary) hover:bg-(--surface-hover) disabled:opacity-40 disabled:cursor-not-allowed transition-[background-color,border-color,color] duration-150"
							>
								{certImporting && <LoadingMark className="mr-1.5 inline-block size-3 align-[-1px]" />}
								{certImporting ? t("settings.importingPfx") : t("settings.importPfx")}
							</button>
						</div>
					}
				/>
				</SettingsGroup>
				<SettingsGroup title={t("settings.sectionDeveloper")}>
				<SettingRow
					icon={<FaCode />}
					label={t("settings.devTools")}
					description={t("settings.devToolsDesc")}
					badge={t("settings.restartRequired")}
					right={
						<Toggle
							checked={appConfig.openDevTools}
							onChange={(v) => setConfig("openDevTools", v)}
						/>
					}
				/>
				<SettingRow
					icon={<FaBook />}
					label={t("nav.apiReference")}
					description={t("apiReference.subtitle")}
					right={<button onClick={() => setView("api-reference")} className="h-7 rounded-[6px] border border-(--border) bg-(--control) px-3 text-[11px] font-medium text-(--text-primary) hover:bg-(--surface-hover)">{t("settings.open")}</button>}
				/>
				</SettingsGroup>
				<SettingsGroup title={t("settings.groupMatchDb")}>
					<MatchDbSettings />
				</SettingsGroup>
				<SettingsGroup title={t("settings.groupClientApi")}>
				<SettingRow
					icon={<FaComments />}
					label={t("settings.chatApiLabel")}
					description={
						clientPort
							? `https://127.0.0.1:${clientPort}/chat/v6/messages`
							: t("settings.clientNotRunning")
					}
					right={
						<div className="flex gap-2 items-center">
							<code className="text-[11px] text-(--text-secondary) bg-(--control) border border-(--border) px-2 py-1 rounded-[5px]">
								{clientPort ?? "—"}
							</code>
							<button
								onClick={() => {
									if (!clientPort) return;
									invoke("open_url", { args: [`https://127.0.0.1:${clientPort}/chat/v6/messages`] }).catch(reportIpcError);
								}}
								disabled={!clientPort}
								className="flex h-7 items-center gap-1.5 px-2.5 rounded-[6px] text-[11px] font-medium border border-(--border) bg-(--control) text-(--text-secondary) hover:text-(--text-primary) hover:bg-(--surface-hover) disabled:opacity-40 disabled:cursor-not-allowed transition-[background-color,border-color,color] duration-150"
							>
								<FaArrowUpRightFromSquare className="w-3 h-3" />
								{t("settings.open")}
							</button>
							<button
								onClick={() => {
									if (!clientPort) return;
									invoke("clipboard_set", { args: [`https://127.0.0.1:${clientPort}/chat/v6/messages`] }).catch(reportIpcError);
									setCopied("chat");
									setTimeout(() => setCopied(null), 2000);
								}}
								disabled={!clientPort}
								className="flex h-7 items-center gap-1.5 px-2.5 rounded-[6px] text-[11px] font-medium border border-(--border) bg-(--control) text-(--text-secondary) hover:text-(--text-primary) hover:bg-(--surface-hover) disabled:opacity-40 disabled:cursor-not-allowed transition-[background-color,border-color,color] duration-150"
							>
								{copied === "chat" ? <FaCheck className="w-3 h-3 text-green-400" /> : <FaCopy className="w-3 h-3" />}
								{copied === "chat" ? t("settings.copied") : t("common.copy")}
							</button>
						</div>
					}
				/>

				<SettingRow
					icon={<FaCode />}
					label={t("settings.swaggerLabel")}
					description={
						clientPort
							? `https://127.0.0.1:${clientPort}/swagger/v3/openapi.json`
							: t("settings.clientNotRunning")
					}
					right={
						<div className="flex gap-2">
							<button
								onClick={() => {
									if (!clientPort) return;
									invoke("open_url", { args: [`https://127.0.0.1:${clientPort}/swagger/v3/openapi.json`] }).catch(reportIpcError);
								}}
								disabled={!clientPort}
								className="flex h-7 items-center gap-1.5 px-2.5 rounded-[6px] text-[11px] font-medium border border-(--border) bg-(--control) text-(--text-secondary) hover:text-(--text-primary) hover:bg-(--surface-hover) disabled:opacity-40 disabled:cursor-not-allowed transition-[background-color,border-color,color] duration-150"
							>
								<FaArrowUpRightFromSquare className="w-3 h-3" />
								{t("settings.open")}
							</button>
							<button
								onClick={() => {
									if (!clientPort) return;
									const url = `https://127.0.0.1:${clientPort}/swagger/v3/openapi.json`;
									invoke("clipboard_set", { args: [url] }).catch(reportIpcError);
									setCopied("url");
									setTimeout(() => setCopied(null), 2000);
								}}
								disabled={!clientPort}
								className="flex h-7 items-center gap-1.5 px-2.5 rounded-[6px] text-[11px] font-medium border border-(--border) bg-(--control) text-(--text-secondary) hover:text-(--text-primary) hover:bg-(--surface-hover) disabled:opacity-40 disabled:cursor-not-allowed transition-[background-color,border-color,color] duration-150"
							>
								{copied === "url" ? <FaCheck className="w-3 h-3 text-green-400" /> : <FaCopy className="w-3 h-3" />}
								{copied === "url" ? t("settings.copied") : t("common.copy")}
							</button>
						</div>
					}
				/>

				<SettingRow
					icon={<FaKey />}
					label={t("settings.clientPasswordLabel")}
					description={clientPassword ? t("settings.clientPasswordDesc") : t("settings.clientNotRunningShort")}
					right={
						<div className="flex gap-2 items-center">
							<code className="text-[11px] text-(--text-secondary) bg-(--control) border border-(--border) px-2 py-1 rounded-[5px] max-w-50 truncate">
								{clientPassword ? (revealPassword ? clientPassword : "•".repeat(12)) : "—"}
							</code>
							<button
								onClick={() => setRevealPassword((v) => !v)}
								disabled={!clientPassword}
								aria-label={revealPassword ? t("settings.hide") : t("settings.reveal")}
								className="flex h-7 items-center px-2 rounded-[6px] text-[11px] border border-(--border) bg-(--control) text-(--text-secondary) hover:text-(--text-primary) hover:bg-(--surface-hover) disabled:opacity-40 disabled:cursor-not-allowed transition-[background-color,color] duration-150"
							>
								{revealPassword ? <FaEyeSlash className="w-3 h-3" /> : <FaEye className="w-3 h-3" />}
							</button>
							<button
								onClick={() => {
									if (!clientPassword) return;
									invoke("clipboard_set", { args: [clientPassword] }).catch(reportIpcError);
									setCopied("pwd");
									setTimeout(() => setCopied(null), 2000);
								}}
								disabled={!clientPassword}
								className="flex h-7 items-center gap-1.5 px-2.5 rounded-[6px] text-[11px] font-medium border border-(--border) bg-(--control) text-(--text-secondary) hover:text-(--text-primary) hover:bg-(--surface-hover) disabled:opacity-40 disabled:cursor-not-allowed transition-[background-color,border-color,color] duration-150"
							>
								{copied === "pwd" ? <FaCheck className="w-3 h-3 text-green-400" /> : <FaCopy className="w-3 h-3" />}
								{copied === "pwd" ? t("settings.copied") : t("common.copy")}
							</button>
						</div>
					}
				/>
				</SettingsGroup>
				</>
			)}
			</div>
			</TabPanelContent>
			</div>
		</div>
	);
};

export default Settings;
