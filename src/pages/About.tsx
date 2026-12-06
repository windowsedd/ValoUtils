import { listenEvent, reportIpcError } from "@/util/ipc";
import { invoke } from "@tauri-apps/api/core";
import { PageHeader, pageBodyClass } from "@/components/section-card";
import { openUrl } from "@/util";
import { Switch } from "@/components/ui/switch";
import { toast } from "@/util/toast";
import { useEffect, useState, type ReactNode } from "react";
import { FaGithub, FaTwitter } from "react-icons/fa6";
import { LuArrowUpRight, LuBug, LuCopy, LuFolderOpen, LuInfo, LuRotateCw } from "react-icons/lu";
import { useTranslation } from "react-i18next";
import valoUtilsIcon from "../../src-tauri/icons/icon.png";

const REPO = "https://github.com/windowsedd/ValoUtils";
const LINKS = [
	{ icon: FaGithub, url: REPO, label: "GitHub", hintKey: "about.githubHint" },
	{ icon: FaTwitter, url: "https://x.com/windowsedd/", label: "X", hintKey: "about.xHint" },
];

const quietButton =
	"flex h-8 shrink-0 items-center gap-1.5 whitespace-nowrap rounded-[6px] border border-(--border) bg-(--control) px-3 text-[12px] font-medium text-(--text-primary) transition-colors hover:bg-(--surface-hover)";

/** A fact in the hero: small caps label over a value; a button when it leads somewhere. */
const Fact = ({ label, value, onClick }: { label: string; value: ReactNode; onClick?: () => void }) => {
	const body = (
		<>
			<span className="block text-[10px] font-medium uppercase tracking-[0.08em] text-(--text-muted)">{label}</span>
			<span className="mt-0.5 block text-[13px] font-semibold text-(--text-primary)">{value}</span>
		</>
	);
	const className = "rounded-[9px] border border-(--line) bg-black/15 px-3 py-2 text-left";
	return onClick ? (
		<button
			type="button"
			onClick={onClick}
			className={`${className} transition-colors hover:border-(--border) hover:bg-(--surface-hover)`}
		>
			{body}
		</button>
	) : (
		<div className={className}>{body}</div>
	);
};

/** A hero tile with a switch: label, the current value, and the toggle. */
const ToggleFact = ({
	label,
	value,
	hint,
	checked,
	disabled,
	onChange,
	testId,
}: {
	label: string;
	value: string;
	hint: string;
	checked: boolean;
	disabled: boolean;
	onChange: (checked: boolean) => void;
	testId: string;
}) => (
	<label
		data-about-toggle={testId}
		title={hint}
		className="flex cursor-pointer items-center justify-between gap-3 rounded-[9px] border border-(--line) bg-black/15 px-3 py-2 transition-colors hover:border-(--border) hover:bg-(--surface-hover)"
	>
		<span className="min-w-0">
			<span className="block text-[10px] font-medium uppercase tracking-[0.08em] text-(--text-muted)">{label}</span>
			<span className="mt-0.5 block text-[13px] font-semibold text-(--text-primary)">{value}</span>
		</span>
		<Switch checked={checked} disabled={disabled} onCheckedChange={onChange} aria-label={label} />
	</label>
);

/**
 * Where the update check has got to.
 *
 * The backend drives this through `update:*` events and then restarts the app
 * itself, so `downloaded` is a terminal state on this side — there is no "done"
 * to return to.
 */
type UpdateStage = "idle" | "checking" | "downloading" | "downloaded" | "upToDate" | "error";

const BUSY: ReadonlySet<UpdateStage> = new Set<UpdateStage>(["checking", "downloading", "downloaded"]);

type UpdateConfig = { autoUpdate?: boolean; betaUpdates?: boolean };

const About = () => {
	const [version, setVersion] = useState<string | null>(null);
	const [stage, setStage] = useState<UpdateStage>("idle");
	const [nextVersion, setNextVersion] = useState<string | null>(null);
	const [updateError, setUpdateError] = useState<string | null>(null);
	const [config, setConfig] = useState<UpdateConfig | null>(null);
	const { t } = useTranslation();

	useEffect(() => {
		let active = true;
		invoke<string>("version")
			.then((reply) => {
				if (active) setVersion(reply);
			})
			.catch((error) => {
				if (active) reportIpcError(error);
			});
		invoke<UpdateConfig>("config_get_all")
			.then((reply) => {
				if (active) setConfig(reply ?? {});
			})
			.catch(() => {
				if (active) setConfig({});
			});
		return () => {
			active = false;
		};
	}, []);

	useEffect(() => {
		const onError = (message: unknown) => {
			setUpdateError(typeof message === "string" && message ? message : null);
			setStage("error");
		};
		const onAvailable = (message: unknown) => {
			const next = (message as { version?: unknown } | null)?.version;
			setNextVersion(typeof next === "string" ? next : null);
			setStage("downloading");
		};
		const onChecking = () => {
			setUpdateError(null);
			setNextVersion(null);
			setStage("checking");
		};

		// Progress arrives as a bare tick with no byte counts, so it only confirms
		// the download is alive — the bar it drives has to stay indeterminate.
		const stops = [
			listenEvent("update:checking", onChecking),
			listenEvent("update:available", onAvailable),
			listenEvent("update:download-progress", () => setStage("downloading")),
			listenEvent("update:downloaded", () => setStage("downloaded")),
			listenEvent("update:not-available", () => setStage("upToDate")),
			listenEvent("update:error", onError),
		];
		return () => stops.forEach((stop) => stop());
	}, []);

	const busy = BUSY.has(stage);
	const statusLine: Record<UpdateStage, string | null> = {
		idle: null,
		checking: t("about.checking"),
		downloading: nextVersion
			? t("about.downloadingVersion", { version: nextVersion })
			: t("about.downloading"),
		downloaded: t("about.installed"),
		upToDate: t("about.upToDate"),
		error: updateError ?? t("about.updateFailed"),
	};
	const pillTone =
		stage === "error"
			? "border-(--signal-neg)/35 bg-(--signal-neg)/10 text-(--signal-neg)"
			: stage === "upToDate" || stage === "downloaded"
				? "border-(--signal-pos)/35 bg-(--signal-pos)/10 text-(--signal-pos)"
				: "border-(--border) bg-(--control) text-(--text-secondary)";

	const channel = config ? t(config.betaUpdates === true ? "about.channelBeta" : "about.channelStable") : "—";
	/** A beta build (1.0.18-beta.2) can go back to the stable release at once. */
	const onBetaBuild = (version ?? "").includes("-");
	const switchToStable = () => {
		setConfig((current) => ({ ...current, betaUpdates: false }));
		window.dispatchEvent(new CustomEvent("valoutils:config-changed", { detail: { key: "betaUpdates", value: false } }));
		invoke("analytics_track", { args: ["about:switch-to-stable"] }).catch(reportIpcError);
		invoke("update_switch_to_stable").catch(reportIpcError);
	};
	const autoUpdate = config ? t(config.autoUpdate === false ? "about.off" : "about.on") : "—";
	/**
	 * Auto-update and beta updates live here (not in Settings): the same config
	 * keys the updater reads, and the same change event Settings used to send.
	 */
	const setUpdateOption = (key: "autoUpdate" | "betaUpdates", enabled: boolean) => {
		setConfig((current) => ({ ...current, [key]: enabled }));
		invoke("config_set", { args: [key, enabled] }).catch(reportIpcError);
		window.dispatchEvent(new CustomEvent("valoutils:config-changed", { detail: { key, value: enabled } }));
		invoke("analytics_track", { args: [`about:${key}`, JSON.stringify({ enabled })] }).catch(reportIpcError);
	};
	const copyVersionInfo = () => {
		const info = [
			`ValoUtils v${version ?? "?"}`,
			`${t("about.channel")}: ${channel}`,
			`${t("about.autoUpdate")}: ${autoUpdate}`,
			navigator.userAgent,
		].join("\n");
		invoke("clipboard_set", { args: [info] })
			.then(() => toast.success(t("about.versionInfoCopied")))
			.catch(reportIpcError);
	};

	return (
		<div className="h-full flex flex-col animate-fade-in">
			<PageHeader
				icon={<LuInfo className="text-lg" />}
				title={t("nav.about")}
				subtitle={version ? `v${version}` : undefined}
			/>

			<div className={pageBodyClass}>
				{/*
				 * One hero for the app and its update state. Identity, Updates and
				 * Credits used to be three cards with a row or two each; the update
				 * status is now a pill under the name and the facts are tiles.
				 */}
				<section
					data-about-hero=""
					className="panel relative shrink-0 overflow-hidden px-5 py-5"
					style={{
						backgroundImage:
							"radial-gradient(120% 140% at 0% 0%, rgba(255,70,85,0.14), transparent 55%), radial-gradient(120% 140% at 100% 100%, rgba(128,100,233,0.16), transparent 55%)",
					}}
				>
					<div className="flex flex-wrap items-center gap-4">
						<img
							src={valoUtilsIcon}
							alt=""
							aria-hidden="true"
							className="h-16 w-16 shrink-0 rounded-[14px] object-contain"
						/>
						<div className="min-w-[13rem] flex-1">
							<div className="flex flex-wrap items-baseline gap-2">
								<h1 className="text-[24px] font-bold leading-none tracking-[-0.01em] text-(--text-primary)">ValoUtils</h1>
								<span className="rounded-[6px] border border-(--border) bg-(--control) px-1.5 py-0.5 font-mono text-[11px] text-(--text-secondary)">
									{version ? `v${version}` : "—"}
								</span>
							</div>
							<p className="mt-1.5 text-[12px] text-(--text-muted)">{t("about.tagline")}</p>
							{statusLine[stage] && (
								<p
									role="status"
									className={`mt-2.5 inline-flex items-center gap-1.5 rounded-full border px-2.5 py-0.5 text-[11px] font-semibold ${pillTone}`}
								>
									<span
										aria-hidden="true"
										className={`size-1.5 rounded-full bg-current ${busy ? "animate-pulse motion-reduce:animate-none" : ""}`}
									/>
									{statusLine[stage]}
								</p>
							)}
							{/*
							 * Indeterminate by necessity, not by choice: the updater reports
							 * progress without byte counts, so a percentage would be invented.
							 */}
							{(stage === "checking" || stage === "downloading") && (
								<div className="mt-2 h-0.5 w-full max-w-64 overflow-hidden rounded-full bg-(--control)">
									<div className="h-full rounded-full bg-(--accent) animate-[progress-indeterminate_1.4s_ease-in-out_infinite] motion-reduce:w-full motion-reduce:animate-none" />
								</div>
							)}
						</div>
						<div className="flex shrink-0 flex-wrap items-center gap-2">
							<button
								type="button"
								disabled={busy}
								onClick={() => invoke("update_check").catch(reportIpcError)}
								className="flex h-8 shrink-0 items-center gap-1.5 whitespace-nowrap rounded-[6px] border border-(--accent-border) bg-(--accent-soft) px-3 text-[12px] font-medium text-(--accent-selected) transition-colors hover:bg-(--accent-soft-hover) disabled:cursor-not-allowed disabled:opacity-40"
							>
								<LuRotateCw className={`h-3 w-3 ${busy ? "animate-spin motion-reduce:animate-none" : ""}`} />
								{t("about.checkForUpdates")}
							</button>
							{onBetaBuild && (
								<button
									type="button"
									data-switch-stable=""
									disabled={busy}
									onClick={switchToStable}
									title={t("about.switchToStableHint")}
									className={`${quietButton} disabled:cursor-not-allowed disabled:opacity-40`}
								>
									{t("about.switchToStable")}
								</button>
							)}
							<button type="button" onClick={() => openUrl(`${REPO}/releases`)} className={quietButton}>
								{t("about.releaseNotes")}
								<LuArrowUpRight className="h-3 w-3" aria-hidden="true" />
							</button>
						</div>
					</div>
					<div className="mt-5 grid grid-cols-[repeat(auto-fit,minmax(9rem,1fr))] gap-2">
						<ToggleFact
							testId="autoUpdate"
							label={t("about.autoUpdate")}
							value={autoUpdate}
							hint={t("settings.autoUpdateDesc")}
							checked={config?.autoUpdate !== false}
							disabled={!config}
							onChange={(enabled) => setUpdateOption("autoUpdate", enabled)}
						/>
						<ToggleFact
							testId="betaUpdates"
							label={t("settings.betaUpdates")}
							value={channel}
							hint={t("settings.betaUpdatesDesc")}
							checked={config?.betaUpdates === true}
							disabled={!config}
							onChange={(enabled) => setUpdateOption("betaUpdates", enabled)}
						/>
						<Fact label={t("about.madeBy")} value="windowsed" onClick={() => openUrl("https://github.com/windowsedd")} />
					</div>
				</section>

				<div className="grid shrink-0 gap-3.5 [grid-template-columns:repeat(auto-fit,minmax(min(100%,20rem),1fr))]">
					<section className="panel px-4 py-3.5">
						<h2 className="mb-2.5 text-[12px] font-semibold text-(--text-secondary)">{t("about.sectionLinks")}</h2>
						<div className="flex flex-col gap-1.5">
							{LINKS.map(({ icon: Icon, url, label, hintKey }) => (
								<button
									key={url}
									type="button"
									onClick={() => openUrl(url)}
									className="group flex items-center gap-2.5 rounded-[8px] border border-(--line) bg-(--surface) px-2.5 py-2 text-left transition-colors hover:border-(--border) hover:bg-(--surface-hover)"
								>
									<span className="grid size-7 shrink-0 place-items-center rounded-[7px] bg-(--control) text-[13px] text-(--text-secondary)">
										<Icon aria-hidden="true" />
									</span>
									<span className="min-w-0 flex-1">
										<span className="block text-[12px] font-medium text-(--text-primary)">{label}</span>
										<span className="block truncate text-[11px] text-(--text-muted)">{t(hintKey)}</span>
									</span>
									<LuArrowUpRight
										aria-hidden="true"
										className="h-3.5 w-3.5 text-(--text-muted) transition-colors group-hover:text-(--text-primary)"
									/>
								</button>
							))}
						</div>
					</section>

					<section className="panel px-4 py-3.5">
						<h2 className="mb-1 text-[12px] font-semibold text-(--text-secondary)">{t("about.sectionSupport")}</h2>
						<p className="mb-3 text-[11px] leading-4 text-(--text-muted)">{t("about.supportHint")}</p>
						<div className="flex flex-wrap gap-2">
							<button type="button" onClick={() => invoke("logs_open").catch(reportIpcError)} className={quietButton}>
								<LuFolderOpen className="h-3.5 w-3.5" aria-hidden="true" />
								{t("about.openLogs")}
							</button>
							<button type="button" onClick={copyVersionInfo} className={quietButton}>
								<LuCopy className="h-3.5 w-3.5" aria-hidden="true" />
								{t("about.copyVersionInfo")}
							</button>
							<button type="button" onClick={() => openUrl(`${REPO}/issues/new`)} className={quietButton}>
								<LuBug className="h-3.5 w-3.5" aria-hidden="true" />
								{t("about.reportBug")}
								<LuArrowUpRight className="h-3 w-3" aria-hidden="true" />
							</button>
						</div>
					</section>
				</div>

				<p className="pt-1 text-center text-[11px] text-(--text-muted)">{t("about.disclaimer")}</p>
			</div>
		</div>
	);
};

export default About;
