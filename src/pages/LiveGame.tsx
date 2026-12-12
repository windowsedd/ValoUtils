import { LiveGameStatePanel } from "@/components/live-game/live-game-state-panel";
import { LastMatchCard } from "@/components/live-game/last-match-card";
import { LiveEventLog, alliedLockEvents } from "@/components/live-game/live-event-log";
import { useLiveGameSession } from "@/components/live-game/live-game-session";
import { LiveScoutTable } from "@/components/live-game/live-scout-table";
import { useLiveGameAssets } from "@/components/live-game/use-live-game-assets";
import { PageHeader, PageTabs } from "@/components/section-card";
import { TabPanelContent } from "@/util/motion";
import type { LivePlayer } from "@/types/live-game";
import { useMemo, useState } from "react";
import { LuCrosshair, LuScrollText, LuUsers } from "react-icons/lu";
import { useTranslation } from "react-i18next";

const EMPTY_PLAYERS: LivePlayer[] = [];

const LIVE_TABS = ["players", "locks"] as const;
type LiveTab = (typeof LIVE_TABS)[number];
const TAB_STORAGE_KEY = "valoutils.live.tab";

/** The last tab is a per-viewer convenience; storage may be unavailable. */
const readStoredTab = (): LiveTab => {
	try {
		const stored = localStorage.getItem(TAB_STORAGE_KEY);
		return LIVE_TABS.includes(stored as LiveTab) ? (stored as LiveTab) : "players";
	} catch {
		return "players";
	}
};

const LiveGame = () => {
	const { t } = useTranslation();
	const {
		snapshot,
		recent,
		error,
		loginRequired,
		loading,
		refreshing,
		endedMatch,
		dismissEndedMatch,
		requestSnapshot,
		refreshSnapshot,
	} = useLiveGameSession();

	const players = snapshot?.players ?? EMPTY_PLAYERS;
	const assets = useLiveGameAssets(players);
	const activeSnapshot = useMemo(
		() => snapshot && snapshot.state !== "idle" ? snapshot : null,
		[snapshot],
	);
	const [storedTab, setStoredTab] = useState<LiveTab>(readStoredTab);
	const chooseTab = (next: LiveTab) => {
		setStoredTab(next);
		try {
			localStorage.setItem(TAB_STORAGE_KEY, next);
		} catch {
			/* Remembering the tab is a convenience. */
		}
	};
	// Lock order only exists in agent select and a match; elsewhere it's Players.
	const hasLocks = activeSnapshot?.state === "pregame" || activeSnapshot?.state === "coregame";
	const tab: LiveTab = hasLocks ? storedTab : "players";
	const [instantTab, setInstantTab] = useState(false);
	const lockCount = hasLocks ? alliedLockEvents(activeSnapshot?.events ?? [], players).length : 0;
	// The match that just ended, shown until the next one starts or it's dismissed.
	const showLastMatch = Boolean(endedMatch) && !loginRequired;

	return (
		<div className="relative h-full min-h-0 flex flex-col animate-fade-in motion-reduce:animate-none">
			<PageHeader
				icon={<LuCrosshair className="text-lg" />}
				title={t("liveGame.title")}
				tabs={!loginRequired && hasLocks ? (
					<PageTabs
						label={t("liveGame.title")}
						value={tab}
						onChange={chooseTab}
						onInputModality={(modality) => setInstantTab(modality === "keyboard")}
						tabs={[
							{ id: "players", label: t("liveGame.tabPlayers"), icon: <LuUsers /> },
							{ id: "locks", label: t("liveGame.lockOrder"), icon: <LuScrollText />, count: lockCount },
						]}
					/>
				) : undefined}
			/>

			{showLastMatch && endedMatch && (
				<div className="shrink-0 px-6 pt-4">
					<LastMatchCard match={endedMatch} assets={assets} onDismiss={dismissEndedMatch} />
				</div>
			)}
			{loading && (!snapshot || snapshot.state === "idle") && <LiveGameStatePanel kind="loading" />}
			{!loading && loginRequired && (
				<LiveGameStatePanel kind="login" onRetry={refreshSnapshot} />
			)}
			{!loading && !loginRequired && error && !snapshot && (
				<LiveGameStatePanel kind="error" detail={error} onRetry={requestSnapshot} />
			)}
			{!loading && !loginRequired && !error && snapshot?.state === "idle" && (
				<LiveGameStatePanel kind="idle" />
			)}
			{!loginRequired && activeSnapshot && (
				// Players: the summary and roster scroll as one column at full width.
				// Lock order: its own tab, so it never takes width from the roster.
				<div className="min-h-0 flex-1 overflow-y-auto px-6 pt-5 pb-6" role={hasLocks ? "tabpanel" : undefined}>
					<TabPanelContent
						activeKey={tab}
						index={tab === "players" ? 0 : 1}
						instant={instantTab}
					>
						{tab === "players" ? (
							<LiveScoutTable
								snapshot={activeSnapshot}
								assets={assets}
								recent={recent}
								refreshing={refreshing}
								refreshError={error ?? undefined}
								onRefresh={refreshSnapshot}
							/>
						) : (
							<LiveEventLog events={activeSnapshot.events ?? []} players={players} agents={assets.agents} />
						)}
					</TabPanelContent>
				</div>
			)}
		</div>
	);
};

export default LiveGame;
