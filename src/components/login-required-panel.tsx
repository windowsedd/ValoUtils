import { reportIpcError } from "@/util/ipc";
import { ClientConfigWakeButton } from "./client-config-wake-button";
import { RiotClientActions } from "./riot-client-actions";
import { Button } from "./ui/button";
import { invoke } from "@tauri-apps/api/core";
import { useCallback,  useEffect, useRef, useState, type ReactNode  } from "react";
import { LuMonitor, LuPlay } from "react-icons/lu";
import { useTranslation } from "react-i18next";

/**
 * `relay` routes the client through the local client-config server so presence
 * masking works; `normal` is a plain launch for when that isn't wanted;
 * `client` opens the Riot Client through the relay without launching a game.
 */
type LaunchMode = "relay" | "normal" | "client";

const LAUNCH_CHANNEL: Record<LaunchMode, string> = {
	relay: "riot_launch_with_config",
	normal: "riot_launch_normal",
	client: "riot_open_client_with_config",
};

type LoginRequiredPanelProps = {
	icon?: ReactNode;
	title: string;
	description: string;
	/** Extra action rendered beside Launch — Chat passes its Refresh through here. */
	children?: ReactNode;
	/**
	 * Refetch the page's data. Called as soon as a Riot Client appears, then on a
	 * slow beat while one is running, so the page recovers on its own once the
	 * sign-in completes instead of stranding the user on this panel.
	 */
	onRetry?: () => void;
};

/**
 * The "Riot Client not signed in" state, shared by every page that needs a
 * session.
 *
 * Telling someone to go open the Riot Client and then leaving them to find it
 * themselves is a dead end, so this panel offers to start it — through the XMPP
 * relay, the same path the Bot page uses, so presence masking is available from
 * the moment the client comes up.
 *
 * `--client-config-url` is only read at process start, so the backend refuses to
 * launch while a client is already alive. The button tracks
 * `client:config-status` and steps aside with an explanation rather than handing
 * that error back after the click.
 */
export const LoginRequiredPanel = ({
	icon,
	title,
	description,
	children,
	onRetry,
}: LoginRequiredPanelProps) => {
	const { t } = useTranslation();
	const [clientRunning, setClientRunning] = useState<boolean | null>(null);
	/** The game process itself, not just the Riot Client. */
	const [valorantRunning, setValorantRunning] = useState(false);
	const [configRunning, setConfigRunning] = useState<boolean | null>(null);
	/** The running client is connected through the XMPP relay. */
	const [relayActive, setRelayActive] = useState(false);
	/** Which button is in flight, so only that one shows the pending label. */
	const [launching, setLaunching] = useState<LaunchMode | null>(null);
	const [error, setError] = useState<string | null>(null);
	/** What a launch through an already-open client is doing. */
	const [notice, setNotice] = useState<string | null>(null);
	// Held in a ref so a caller passing an inline arrow doesn't restart the poll
	// on every render.
	const retry = useRef(onRetry);
	retry.current = onRetry;

	const applyLaunch = useCallback((message: any) => {
			setLaunching(null);
			try {
				const data = message;
				setError(data?.success ? null : data?.error || t("common.launchFailed"));
				setNotice(
					data?.success && data.runningClient
						? t(data.waitingForSignIn ? "common.launchAfterSignIn" : "common.launchFromClient")
						: null,
				);
			} catch {
				setError(t("common.launchFailed"));
			}
		}, [t]);

	useEffect(() => {
const applyStatus = (message: any) => {
			try {
				const data = message;
				if (!data?.success) return;
				setConfigRunning(typeof data.running === "boolean" ? data.running : null);
				setValorantRunning(data.valorantRunning === true);
				setRelayActive(Number(data.activeConnections) > 0);
				const running = Boolean(data.riotClientRunning);
				setClientRunning((previous) => {
					// A client just appeared — the session may already be usable.
					if (running && previous === false) retry.current?.();
					return running;
				});
			} catch {
				/* Keep the last known state rather than flickering the button. */
			}
		};

		let active = true;

		const poll = () => invoke<any>("client_config_status").then(reply => { if (active) applyStatus(reply); }).catch(error => { if (active) applyStatus({ success: false, error: String(error) }); });
		poll();
		// Once the client is up the page's own poll picks the session up, so this
		// only has to notice the window opening.
		const timer = setInterval(poll, 3000);
		return () => {active = false;

			clearInterval(timer);

		};
	}, [t]);

	// Signing in takes a while after the window opens, and there is no event for
	// it, so poll the page's own fetch while a client is alive. Nothing to gain by
	// retrying when no client is running, so that case stays idle.
	useEffect(() => {
		if (!onRetry || clientRunning !== true) return;
		const timer = setInterval(() => retry.current?.(), 5000);
		return () => clearInterval(timer);
	}, [onRetry, clientRunning]);

	const launch = (mode: LaunchMode) => {
		setLaunching(mode);
		setError(null);
		setNotice(null);
		invoke<any>(LAUNCH_CHANNEL[mode], { args: ["valorant", "live"] }).then(applyLaunch).catch(error => applyLaunch({ success: false, error: String(error) }));
		invoke("analytics_track", { args: ["riot_launch", JSON.stringify({ from: "loginRequired", mode })] }).catch(reportIpcError);
	};

	const alreadyRunning = clientRunning === true;
	const busy = launching !== null;

	return (
		<div className="flex flex-1 items-center justify-center p-6">
			<div
				data-login-required=""
				className="panel flex w-full max-w-md flex-col items-center gap-2 px-6 py-7 text-center"
			>
				{icon && <span className="mb-1 text-3xl text-(--text-muted)">{icon}</span>}
				<p className="text-[13px] font-semibold text-(--text-primary)">{title}</p>
				<p className="text-[12px] leading-5 text-(--text-muted)">{description}</p>
				{/* An open client with no session is the sign-in screen: say that the
				    page is waiting for it, not that something failed. */}
				{alreadyRunning && !valorantRunning && (
					<div data-waiting-sign-in="" role="status" className="mt-2 flex flex-col items-center gap-1">
						<span className="inline-flex items-center gap-2 rounded-full border border-(--border) bg-(--control) px-3 py-1 text-[12px] font-medium text-(--text-primary)">
							<span className="h-2 w-2 rounded-full bg-(--signal-warn) animate-pulse motion-reduce:animate-none" aria-hidden="true" />
							{t("common.waitingForSignIn")}
						</span>
						{onRetry && <span className="text-[11px] leading-4 text-(--text-muted)">{t("common.waitingForSignInHint")}</span>}
					</div>
				)}
				<ClientConfigWakeButton running={configRunning} disabled={launching !== null} from="loginRequired"
					onReady={() => { setConfigRunning(true); retry.current?.(); }} />

				<div className="mt-3 flex flex-wrap items-center justify-center gap-2">
					{valorantRunning ? (
						// Launching again would only focus the running client, so the two
						// launch buttons become one status that says the game is up.
						<button
							type="button"
							disabled
							data-valorant-playing=""
							className="flex h-8 items-center gap-2 rounded-[6px] border border-(--signal-pos)/40 bg-(--signal-pos)/10 px-3 text-[12px] font-medium text-(--signal-pos) disabled:cursor-default"
						>
							<span className="h-2 w-2 rounded-full bg-(--signal-pos) animate-pulse motion-reduce:animate-none" aria-hidden="true" />
							{t("common.playing")}
						</button>
					) : alreadyRunning ? (
						// An open client starts the game itself (its Play button), so
						// relay vs normal no longer applies and nothing needs a restart.
						<Button variant="accent" size="lg" pending={launching === "relay"} disabled={busy} onClick={() => launch("relay")}>
							{launching !== "relay" && <LuPlay aria-hidden="true" />}
							{launching === "relay" ? t("common.launching") : t("common.launchValorant")}
						</Button>
					) : (
					<>
					{/* The relay launch is the main action (purple): it opens VALORANT with chat,
					    presence and the Dummy Bot working. Opening only the client and a
					    normal launch (no relay) are the quieter alternatives. */}
					<button
						type="button"
						onClick={() => launch("relay")}
						disabled={busy || alreadyRunning}
						data-launch-primary=""
						className="flex h-8 shrink-0 items-center gap-1.5 whitespace-nowrap rounded-[6px] border border-(--accent-border) bg-(--accent-soft) px-3 text-[12px] font-medium text-(--accent-selected) transition-colors hover:bg-(--accent-soft-hover) disabled:cursor-not-allowed disabled:opacity-40"
					>
						<LuPlay className="h-3 w-3" />
						{launching === "relay" ? t("common.launching") : t("common.launchWithRelay")}
					</button>
					<button
						type="button"
						onClick={() => launch("client")}
						disabled={busy || alreadyRunning}
						title={t("common.openRiotClientHint")}
						className="flex h-8 shrink-0 items-center gap-1.5 whitespace-nowrap rounded-[6px] border border-(--border) bg-(--control) px-3 text-[12px] font-medium text-(--text-primary) transition-colors hover:bg-(--surface-hover) disabled:cursor-not-allowed disabled:opacity-40"
					>
						<LuMonitor className="h-3 w-3" />
						{launching === "client" ? t("common.launching") : t("common.openRiotClient")}
					</button>
					<button
						type="button"
						onClick={() => launch("normal")}
						disabled={busy || alreadyRunning}
						className="flex h-8 shrink-0 items-center gap-1.5 whitespace-nowrap rounded-[6px] border border-(--border) bg-(--control) px-3 text-[12px] font-medium text-(--text-primary) transition-colors hover:bg-(--surface-hover) disabled:cursor-not-allowed disabled:opacity-40"
					>
						<LuPlay className="h-3 w-3" />
						{launching === "normal" ? t("common.launching") : t("common.launchNormal")}
					</button>
					</>
					)}
					{children}
				</div>

				{valorantRunning ? (
					<p className="mt-2 text-[11px] leading-4 text-(--text-muted)">{t("common.playingHint")}</p>
				) : (
					alreadyRunning &&
					!relayActive && (
						<p className="mt-2 text-[11px] leading-4 text-(--signal-warn)">
							{t("common.riotClientRunningHint")}
						</p>
					)
				)}
				{notice && <p className="mt-2 text-[11px] leading-4 text-(--text-secondary)">{notice}</p>}
				{/* A client ValoUtils didn't start can't be repointed at the relay;
				    restarting through it is optional, only for chat/presence/bot. */}
				{alreadyRunning && (
					<RiotClientActions
						from="loginRequired"
						actions={relayActive ? ["close"] : ["restart", "close"]}
						className="mt-2"
					/>
				)}
				{error && (
					<p role="alert" className="mt-2 text-[11px] leading-4 text-(--signal-neg)">
						{error}
					</p>
				)}
			</div>
		</div>
	);
};

export default LoginRequiredPanel;
