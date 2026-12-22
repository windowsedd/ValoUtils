import { RankShieldBadge } from "@/components/rank-shield-badge";
import type { LiveGameEvent, LiveGameResponse, LivePlayer, RecentStatsState, WeaponSkin } from "@/types/live-game";
import { localize, weaponSkinKey } from "@/util/valorant-assets";
import { mapIcon, mapName, mapSplash } from "@/util/valorant-maps";
import { queueLabel } from "@/util/valorant-queues";
import { tierColor, tierName } from "@/util/valorant-ranks";
import { useEffect, useMemo, useState, type ReactNode } from "react";
import { FaArrowRotateRight, FaChevronDown } from "react-icons/fa6";
import { LuCopy, LuCrosshair, LuFingerprint } from "react-icons/lu";
import { invoke } from "@tauri-apps/api/core";
import { toast } from "@/util/toast";
import { ContextMenu, ContextMenuContent, ContextMenuItem, ContextMenuLabel, ContextMenuTrigger } from "@/components/ui/context-menu";
import { reportIpcError } from "@/util/ipc";
import { useTranslation } from "react-i18next";
import { partyColor, rowAccentColor } from "./party-accent";
import { EncounterBadge } from "@/components/encounter-badge";
import { encounterFor, useEncounters, type Encounters } from "@/util/encounters";
import { initialSeasonId } from "./act-rank";
import { ActRankPanel } from "./act-rank-panel";
import { buildTeamMatchup } from "./live-game-metrics";
import { livePlayerStatsKey } from "./live-game-events";
import { groupPlayersByParty, orderTeamsSelfFirst, selfTeamId } from "./live-party-order";
import { LivePlayerHistory } from "./live-player-history";
import { LiveTeamMatchup } from "./live-team-matchup";
import { PreviousActsPanel } from "./previous-acts-panel";
import type { LiveGameAssets } from "./use-live-game-assets";

type Snapshot = Extract<LiveGameResponse, { success: true }>;

type Props = {
	snapshot: Snapshot;
	assets: LiveGameAssets;
	recent: Record<string, RecentStatsState>;
	refreshing: boolean;
	refreshError?: string;
	onRefresh: () => void;
};


/** Roster columns follow the table's own width, not the window's: the Events
 *  sidebar and page inset make the table far narrower than the viewport, and the
 *  fixed tracks then pushed the chevron past the right edge. Breakpoints are the
 *  minimum each template needs (tracks + gaps + padding + 3px party accent). */
const ROSTER_COLUMNS = "grid-cols-[minmax(150px,1.5fr)_88px_44px_52px_56px_34px] @min-[51rem]:grid-cols-[minmax(180px,300px)_110px_44px_140px_52px_56px_52px_52px_minmax(34px,1fr)] @min-[63rem]:grid-cols-[minmax(180px,300px)_76px_110px_44px_140px_52px_56px_52px_52px_100px_minmax(34px,1fr)]";

const statsErrorText = (error: string, t: ReturnType<typeof useTranslation>["t"]) =>
	error === "rateLimited"
		? t("liveGame.rateLimited")
		: error === "unavailable" ? t("liveGame.failedToLoad") : error;

const teamMeta = (teamId: string, t: ReturnType<typeof useTranslation>["t"]) => {
	switch (teamId) {
		case "Blue": return { label: t("liveGame.teamBlue"), color: "#60a5fa" };
		case "Red": return { label: t("liveGame.teamRed"), color: "#f87171" };
		case "Ally": return { label: t("liveGame.teamAlly"), color: "#4ade80" };
		case "Enemy": return { label: t("liveGame.teamEnemy"), color: "#f87171" };
		default: return { label: t("liveGame.players"), color: "#22d3ee" };
	}
};

/** RR reads as its own column — mixing it into the rank cell made "Gold 2 · 66"
 *  hard to scan and impossible to compare down the row. */
const RrValue = ({ tier, rr, stats }: { tier: number; rr?: number; stats?: RecentStatsState }) => {
	const { t } = useTranslation();
	if (tier <= 0 || typeof rr !== "number") {
		return <span aria-label={t("liveGame.unavailable")} className="text-xs text-gray-700">—</span>;
	}
	return (
		<span className="flex items-center gap-1.5">
			<span className="text-xs tabular-nums text-gray-300">{rr}</span>
			{stats && stats.status !== "loading" && (
				<RankShieldBadge
					tier={tier}
					remaining={stats?.status === "ready" ? stats.stats.rankShields : null}
					inline
				/>
			)}
		</span>
	);
};

const RankValue = ({ tier, act, assets }: { tier: number; act?: string; assets: LiveGameAssets }) => {
	const { t } = useTranslation();
	const icon = assets.tiers.get(tier)?.icon;
	return (
		<div className="min-w-0 flex items-center gap-1.5">
			{icon && <img src={icon} alt="" className="w-5 h-5 object-contain shrink-0" />}
			<div className="min-w-0 flex items-baseline text-xs">
				<span className="truncate font-semibold" style={{ color: tier > 0 ? tierColor(tier) : "#6b7280" }}>
					{tier > 0 ? tierName(tier) : <span aria-label={t("liveGame.unavailable")}>—</span>}
				</span>
				{tier > 0 && act && <span className="shrink-0 text-gray-500 font-normal"> · {act}</span>}
			</div>
		</div>
	);
};

const formatStreakRr = (rr: number) => (rr === 0 ? "" : ` · ${rr > 0 ? "+" : ""}${rr}`);

const StreakBadge = ({ state }: { state?: RecentStatsState }) => {
	const { t } = useTranslation();
	if (!state || state.status === "loading") return <span className="inline-block h-3 w-8 rounded bg-white/8 animate-pulse motion-reduce:animate-none" />;
	if (state.status === "error") return null;
	const streak = state.stats.streak;
	if (!streak?.kind || streak.matches < 1) return null;
	const label = t(streak.kind === "win" ? "liveGame.winStreak" : "liveGame.loseStreak", { count: streak.matches });
	return (
		<span
			className={`shrink-0 rounded px-1.5 py-0.5 text-[9px] font-bold uppercase tracking-wide ${
				streak.kind === "win" ? "bg-emerald-400/10 text-emerald-300" : "bg-red-400/10 text-red-300"
			}`}
			title={t(streak.kind === "win" ? "liveGame.winStreakHint" : "liveGame.loseStreakHint", { count: streak.matches, rr: streak.rr })}
		>
			{label}{formatStreakRr(streak.rr)}
		</span>
	);
};

const StatValue = ({ state, field }: { state?: RecentStatsState; field: "kd" | "winRate" | "acs" | "dpr" }) => {
	const { t } = useTranslation();
	if (!state || state.status === "loading") return <span className="inline-block h-3 w-9 rounded bg-white/8 animate-pulse motion-reduce:animate-none" />;
	if (state.status === "error") return <span className="text-[10px] text-gray-600">{t("liveGame.unavailable")}</span>;
	const value = state.stats[field] ?? 0;
	return <span className="text-xs font-semibold tabular-nums text-gray-200">{field === "winRate" ? `${value.toFixed(0)}%` : field === "kd" ? value.toFixed(2) : value.toFixed(0)}</span>;
};

/** Whole seconds until `endsAt` (Unix ms), ticking each second; null without one. */
const useSecondsLeft = (endsAt: number | undefined) => {
	const [now, setNow] = useState(() => Date.now());
	useEffect(() => {
		if (!endsAt) return;
		setNow(Date.now());
		const timer = window.setInterval(() => setNow(Date.now()), 1000);
		return () => window.clearInterval(timer);
	}, [endsAt]);
	return endsAt ? Math.max(0, Math.ceil((endsAt - now) / 1000)) : null;
};

/**
 * An ally's state in agent select, and in the match how fast they locked. Riot
 * sends whether they've locked, never when, so the time is from ValoUtils'
 * first sight of the lock (checked every 2 s); a lock it couldn't time says
 * "Locked" and why in its tooltip.
 */
export const LockStatus = ({ player, lock }: { player: LivePlayer; lock?: LiveGameEvent }) => {
	const { t } = useTranslation();
	const chip = "inline-flex shrink-0 items-center gap-1 rounded-[5px] border px-1.5 py-px text-[10px] font-semibold";
	// In the match Riot sends no selection; the agent-select lock event carries over.
	if (player.selection === "locked" || (!player.selection && lock)) {
		const seconds = typeof lock?.afterMs === "number" ? Math.round(lock.afterMs / 1000) : null;
		if (lock?.fast) {
			return (
				<span data-lock="fast" title={t("liveGame.lockFastHint")} className={`${chip} border-amber-300/40 bg-amber-300/12 text-amber-200`}>
					<span aria-hidden="true">⚡</span>
					{seconds ? t("liveGame.lockFast", { seconds }) : t("liveGame.lockFastShort")}
				</span>
			);
		}
		return (
			<span
				data-lock="locked"
				title={seconds === null ? t("liveGame.lockUntimedHint") : undefined}
				className={`${chip} border-(--signal-pos)/30 bg-(--signal-pos)/10 text-(--signal-pos)`}
			>
				<span aria-hidden="true">✓</span>
				{seconds === null ? t("liveGame.lockLocked") : t("liveGame.lockAfter", { seconds })}
			</span>
		);
	}
	return (
		<span data-lock={player.selection === "selected" ? "hovering" : "choosing"} className={`${chip} border-(--border) bg-(--control) text-(--text-muted)`}>
			{player.selection === "selected" ? t("liveGame.hovering") : t("liveGame.choosing")}
		</span>
	);
};

/** Weapon uuids of the three loadout slots the page shows. */
const LOADOUT_WEAPONS = {
	vandal: "9c82e19d-4575-0200-1a81-3eacf00cf872",
	phantom: "ee8e8d15-496b-07ac-e5f6-8fae5d4c7b1a",
	knife: "2f59173c-4bed-b6c3-2191-dea9b58be9c7",
} as const;
type LoadoutSlot = keyof typeof LOADOUT_WEAPONS;

/**
 * A skin picture that never shows the browser's broken-image X: when the skin
 * has no art or its image fails to load, it shows the plain (standard) gun,
 * dimmed, and only when that fails too, a crosshair mark.
 */
const SkinImage = ({
	src,
	fallback,
	alt,
	className,
	mark,
	title,
}: {
	title?: string;
	src: string | null | undefined;
	fallback: string | null | undefined;
	alt: string;
	className: string;
	mark: ReactNode;
}) => {
	const [failed, setFailed] = useState<string[]>([]);
	const usable = (url: string | null | undefined): url is string => !!url && !failed.includes(url);
	const current = usable(src) ? src : usable(fallback) ? fallback : null;
	if (!current) return <>{mark}</>;
	return (
		<img
			src={current}
			alt={alt}
			title={title}
			onError={() => setFailed((list) => [...list, current])}
			className={`${className} ${current === fallback && current !== src ? "opacity-40" : ""}`}
		/>
	);
};

const SkinCard = ({ weapon, slot, label, assets }: { weapon: WeaponSkin; slot: LoadoutSlot; label: string; assets: LiveGameAssets }) => {
	const { t } = useTranslation();
	const key = weaponSkinKey(weapon);
	const skin = key ? assets.skins.get(key) : null;
	const name = skin ? localize(skin.name) : weapon?.skinId ? label : t("liveGame.unavailable");
	const variant = localize(skin?.variant);
	const level = skin?.level && skin.levels && skin.levels > 1 ? t("liveGame.skinLevel", { level: skin.level, max: skin.levels }) : "";
	return (
		<div className="min-w-0 rounded-[10px] border border-(--line) bg-(--surface) px-2 py-1.5">
			<div className="h-7 flex items-center justify-center">
				<SkinImage
					// Re-try when the equipped skin changes.
					key={key ?? slot}
					src={skin?.icon}
					fallback={assets.weapons.get(LOADOUT_WEAPONS[slot])?.icon}
					alt={name}
					className="max-h-7 w-full object-contain"
					mark={<LuCrosshair aria-hidden="true" className="text-(--text-muted)" />}
				/>
			</div>
			<p className="mt-1 text-[10px] uppercase tracking-wider text-gray-600">{label}</p>
			<p className="text-xs text-gray-300 truncate" title={name}>{name}</p>
			{(variant || level) && (
				<p className="mt-0.5 flex min-w-0 items-center gap-1 text-[10px] text-gray-500" title={[variant, level].filter(Boolean).join(" · ")}>
					{skin?.swatch && variant && <img src={skin.swatch} alt="" className="size-3 shrink-0 rounded-sm" />}
					<span className="truncate">{[variant, level].filter(Boolean).join(" · ")}</span>
				</p>
			)}
		</div>
	);
};

const PlayerRow = ({ player, assets, stats, expanded, onToggle, teamLabel, recentMode, inMatch, agentFallback, encounters, lock, showLock }: {
	player: LivePlayer;
	/** This ally's agent lock, from the snapshot's lock events. */
	lock?: LiveGameEvent;
	/** Agent select, on your team: show Choosing / Locked / Instalock. */
	showLock: boolean;
	/** Who you've met in your recent matches. */
	encounters: Encounters | null;
	assets: LiveGameAssets;
	stats?: RecentStatsState;
	expanded: boolean;
	onToggle: () => void;
	teamLabel: string;
	recentMode: string;
	inMatch: boolean;
	agentFallback: string;
}) => {
	const { t } = useTranslation();
	const agent = player.characterId ? assets.agents.get(player.characterId.toLowerCase()) : undefined;
	const card = player.cardId ? assets.cards.get(player.cardId.toLowerCase()) : undefined;
	const agentName = agent ? localize(agent.name) : agentFallback;
	// "Hide My Name" hides you from opponents, not from your own party — in game
	// your premades still see you, and you obviously know your own name. Riot's
	// name service returns these names regardless of the flag, so masking them
	// here only hid them from the person already allowed to see them.
	const nameHidden = player.incognito && !player.inMyParty;
	const displayName = nameHidden || !player.gameName ? t("liveGame.hidden") : `${player.gameName}#${player.tagLine}`;
	const partyLabel = player.party ? t("liveGame.partyDetected", { party: player.party }) : null;
	const peakAct = player.peakSeasonId ? assets.seasons.get(player.peakSeasonId.toLowerCase())?.label : null;
	const detailsId = `live-player-${player.puuid.replace(/[^a-z0-9]/gi, "-")}`;
	// A hidden name stays hidden here too; the PUUID is not a display name.
	const riotId = nameHidden || !player.gameName ? "" : displayName;
	const copyValue = (value: string, done: string, event: string) => {
		invoke("clipboard_set", { args: [value] })
			.then(() => toast.success(done))
			.catch(reportIpcError);
		invoke("analytics_track", { args: [event] }).catch(reportIpcError);
	};
	const seasonStarts = useMemo(
		() => new Map([...assets.seasons].map(([id, season]) => [id, season.startMillis])),
		[assets.seasons],
	);
	const defaultSeasonId = useMemo(
		() => initialSeasonId(player.competitiveSeasons, player.currentSeasonId, seasonStarts),
		[player.competitiveSeasons, player.currentSeasonId, seasonStarts],
	);
	const [selectedSeasonId, setSelectedSeasonId] = useState<string | null>(defaultSeasonId);
	useEffect(() => {
		if (
			!selectedSeasonId ||
			!player.competitiveSeasons.some((season) => season.seasonId === selectedSeasonId)
		) {
			setSelectedSeasonId(defaultSeasonId);
		}
	}, [defaultSeasonId, player.competitiveSeasons, selectedSeasonId]);
	return (
		<div className="border-b border-(--line) last:border-0" style={{ borderLeft: `3px solid ${rowAccentColor(player.party)}` }}>
			{/* Right click (or the context-menu key) copies the Riot ID or PUUID. */}
			<ContextMenu>
				<ContextMenuTrigger asChild>
					<button
						type="button"
						onClick={onToggle}
						aria-expanded={expanded}
						aria-controls={detailsId}
						aria-label={`${t(expanded ? "liveGame.collapsePlayer" : "liveGame.expandPlayer", { player: displayName })}, ${teamLabel}${partyLabel ? `, ${partyLabel}` : ""}`}
						className={`w-full min-h-12 grid ${ROSTER_COLUMNS} items-center gap-2 px-3 py-1.5 text-left hover:bg-white/4 focus-visible:outline-none focus-visible:shadow-[inset_0_0_0_2px_var(--accent-soft)] transition-colors motion-reduce:transition-none`}
					>
						<div className="flex items-center gap-2 min-w-0">
							<div className="relative w-8 h-9 rounded-md bg-white/5 overflow-hidden shrink-0">
								{(agent?.icon ?? card?.icon) && (
									<img
										src={agent?.icon ?? card?.icon}
										alt={agentName}
										// Only hovering, not locked: the agent shows faded.
										className={`w-full h-full object-cover ${showLock && player.selection === "selected" ? "opacity-45 grayscale-[60%]" : ""}`}
									/>
								)}
								{player.level != null && <span className="absolute inset-x-0 bottom-0 bg-black/70 text-[8px] text-white text-center">{player.level}</span>}
							</div>
							<div className="min-w-0 flex-1">
								<p className="flex items-center gap-1.5 text-xs font-semibold text-white" title={displayName}>
									<span className="truncate">{displayName}</span>
									{player.isSelf && <span className="shrink-0 rounded-[5px] border border-(--accent-border) bg-(--accent-soft) px-1.5 py-0.5 text-[9px] font-medium uppercase tracking-wide text-(--accent-selected)">{t("liveGame.me")}</span>}
									<StreakBadge state={stats} />
									{!player.isSelf && (
										<EncounterBadge encounter={encounterFor(encounters, player.puuid)} recentMatches={encounters?.recentMatches ?? 0} />
									)}
								</p>
								<p className="flex min-w-0 items-center gap-1.5 text-[10px] text-gray-500">
									{showLock && <LockStatus player={player} lock={lock} />}
									<span className="truncate">
										{agentName || t("liveGame.unavailable")}
										{player.party && <span style={{ color: partyColor(player.party) }}> · {partyLabel}</span>}
									</span>
								</p>
							</div>
						</div>
						<div className="hidden @min-[63rem]:flex items-center min-w-0">
							{player.party && <span className="text-[10px] font-medium truncate" style={{ color: partyColor(player.party) }}>{player.party}</span>}
						</div>
						<RankValue tier={player.currentTier} assets={assets} />
						<RrValue tier={player.currentTier} rr={player.currentRR} stats={stats} />
						<div className="hidden @min-[51rem]:block"><RankValue tier={player.peakTier} act={peakAct ?? undefined} assets={assets} /></div>
						<StatValue state={stats} field="kd" />
						<StatValue state={stats} field="winRate" />
						<div className="hidden @min-[51rem]:block"><StatValue state={stats} field="acs" /></div>
						<div className="hidden @min-[51rem]:block"><StatValue state={stats} field="dpr" /></div>
						<div className="hidden @min-[63rem]:flex items-center gap-1">
							{player.loadout ? (["vandal", "phantom", "knife"] as const).map((slot) => {
								const weapon = player.loadout![slot];
								const key = weaponSkinKey(weapon);
								const skin = assets.skins.get(key ?? "");
								return (
									<SkinImage
										key={`${slot}:${key ?? ""}`}
										title={skin ? [localize(skin.name), localize(skin.variant)].filter(Boolean).join(" · ") : undefined}
										src={skin?.icon}
										fallback={assets.weapons.get(LOADOUT_WEAPONS[slot])?.icon}
										alt=""
										className="w-7 h-5 object-contain"
										mark={<span aria-label={t("liveGame.unavailable")} className="w-5 h-1 rounded bg-white/10" />}
									/>
								);
							}) : <span aria-label={t("liveGame.unavailable")} className="text-gray-700">—</span>}
						</div>
						<FaChevronDown className={`justify-self-end text-gray-500 transition-transform motion-reduce:transition-none ${expanded ? "rotate-180" : ""}`} />
					</button>
				</ContextMenuTrigger>
				<ContextMenuContent>
					<ContextMenuLabel>{riotId || player.puuid}</ContextMenuLabel>
					{riotId && (
						<ContextMenuItem onSelect={() => copyValue(riotId, t("matches.riotIdCopied", { riotId }), "live-game:copy-riot-id")}>
							<LuCopy aria-hidden="true" />
							{t("matches.copyRiotId")}
						</ContextMenuItem>
					)}
					<ContextMenuItem onSelect={() => copyValue(player.puuid, t("matches.puuidCopied"), "live-game:copy-puuid")}>
						<LuFingerprint aria-hidden="true" />
						{t("matches.copyPuuid")}
					</ContextMenuItem>
				</ContextMenuContent>
			</ContextMenu>
			{expanded && (
				<div id={detailsId} className="grid grid-cols-1 lg:grid-cols-[1fr_1.5fr] gap-2.5 border-t border-(--line) bg-(--background)/50 px-3 pt-2.5 pb-3">
					<div className="rounded-[10px] border border-(--line) bg-(--surface) p-2.5">
						<p className="mb-1 text-[10px] text-gray-500">{teamLabel}{partyLabel ? ` · ${partyLabel}` : ""}</p>
						{stats?.status === "ready" && stats.stats.streak?.kind && stats.stats.streak.matches > 0 && (
							<p className={`mb-1 text-[10px] font-semibold uppercase tracking-wider ${stats.stats.streak.kind === "win" ? "text-emerald-300" : "text-red-300"}`}>
								{t(stats.stats.streak.kind === "win" ? "liveGame.winStreakHint" : "liveGame.loseStreakHint", { count: stats.stats.streak.matches, rr: stats.stats.streak.rr })}
							</p>
						)}
						<p className="text-[10px] uppercase tracking-widest text-gray-500">{t("liveGame.recentFive", { mode: recentMode })}</p>
						{stats?.status === "ready" ? (
							<><div className="grid grid-cols-2 sm:grid-cols-4 gap-2 mt-1.5">
								<div><p className="text-[10px] text-gray-600">K / D / A</p><p className="text-sm font-semibold tabular-nums">{stats.stats.kills} / {stats.stats.deaths} / {stats.stats.assists}</p></div>
								<div><p className="text-[10px] text-gray-600">{t("liveGame.acs")}</p><p className="text-sm font-semibold tabular-nums">{stats.stats.acs.toFixed(0)}</p></div>
								<div><p className="text-[10px] text-gray-600">{t("liveGame.dpr")}</p><p className="text-sm font-semibold tabular-nums">{(stats.stats.dpr ?? 0).toFixed(0)}</p></div>
								<div><p className="text-[10px] text-gray-600">{t("liveGame.winRate")}</p><p className="text-sm font-semibold tabular-nums">{stats.stats.winRate.toFixed(0)}%</p></div>
							</div><p className="mt-1.5 text-[10px] text-gray-600">{t("liveGame.matchesAnalyzed", { count: stats.stats.matches })}</p></>
						) : stats?.status === "error" ? <p className="mt-3 text-xs text-red-300">{statsErrorText(stats.error, t)}</p> : <div className="mt-3 h-12 rounded bg-white/5 animate-pulse motion-reduce:animate-none" />}
						<div className="mt-1.5 pt-1.5 border-t border-white/5 flex items-center justify-between text-[10px] text-gray-600">
							<span>{t("liveGame.peak")} {peakAct ?? ""}</span><span>{player.peakTier > 0 ? tierName(player.peakTier) : <span aria-label={t("liveGame.unavailable")}>—</span>}</span>
						</div>
					</div>
					<div className="grid grid-cols-1 sm:grid-cols-3 gap-2">
						<SkinCard weapon={player.loadout?.vandal ?? null} slot="vandal" label={t("liveGame.vandal")} assets={assets} />
						<SkinCard weapon={player.loadout?.phantom ?? null} slot="phantom" label={t("liveGame.phantom")} assets={assets} />
						<SkinCard weapon={player.loadout?.knife ?? null} slot="knife" label={t("liveGame.knife")} assets={assets} />
					</div>
					<div className="lg:col-span-2">
						<ActRankPanel
							competitiveSeasons={player.competitiveSeasons}
							assets={assets}
							selectedSeasonId={selectedSeasonId}
							onSeasonChange={setSelectedSeasonId}
						/>
					</div>
					{inMatch && (
						<div className="lg:col-span-2">
							<PreviousActsPanel
								competitiveSeasons={player.competitiveSeasons}
								currentSeasonId={player.currentSeasonId}
								assets={assets}
							/>
						</div>
					)}
					{stats?.status === "ready" && <div className="lg:col-span-2"><LivePlayerHistory history={stats.stats.history} assets={assets} puuid={player.puuid} /></div>}
				</div>
			)}
		</div>
	);
};

export const LiveScoutTable = ({ snapshot, assets, recent, refreshing, refreshError, onRefresh }: Props) => {
	const { t } = useTranslation();
	const [expanded, setExpanded] = useState<string | null>(null);
	const [summaryExpanded, setSummaryExpanded] = useState(false);
	const self = useMemo(() => selfTeamId(snapshot.players), [snapshot.players]);
	const teams = useMemo(() => {
		const groups = new Map<string, LivePlayer[]>();
		for (const player of snapshot.players) {
			const key = player.teamId ?? "all";
			if (!groups.has(key)) groups.set(key, []);
			groups.get(key)!.push(player);
		}
		return orderTeamsSelfFirst([...groups.entries()], ([id]) => id, self);
	}, [snapshot.players, self]);
	const teamSummaries = useMemo(
		() => orderTeamsSelfFirst(snapshot.teams ?? [], (team) => team.id, self),
		[snapshot.teams, self],
	);
	const parties = new Set(snapshot.players.map((player) => player.party).filter(Boolean)).size;
	const matchup = useMemo(() => buildTeamMatchup(snapshot.players, recent), [snapshot.players, recent]);
	const map = mapName(snapshot.match?.mapId, assets.maps);
	const mapArt = mapIcon(snapshot.match?.mapId, assets.maps);
	const recentMode = queueLabel(snapshot.match?.queueId) || t("liveGame.unavailable");
	const inMatch = snapshot.state === "coregame" || snapshot.state === "pregame";
	const isPregame = snapshot.state === "pregame";
	// Played-before badges: your recent matches, read once per lobby view.
	const encounters = useEncounters("", inMatch);
	const allyCount = snapshot.players.filter((player) => player.teamId === "Ally").length;
	const enemyCount = snapshot.players.filter((player) => player.teamId === "Enemy").length;
	const agentFallback = isPregame ? t("liveGame.hiddenAgent") : "";
	const summaryId = `live-match-summary-${(snapshot.rosterKey ?? "roster").replace(/[^a-z0-9]/gi, "-")}`;
	const stateLabel = t(`liveGame.state${snapshot.state === "coregame" ? "Coregame" : snapshot.state === "pregame" ? "Pregame" : "Party"}`);
	const queue = queueLabel(snapshot.match?.queueId);
	// Only teams the snapshot actually has; Deathmatch has no enemy team to average.
	const shownTeams = teamSummaries.slice(0, 2);
	const mapSplashArt = mapSplash(snapshot.match?.mapId, assets.maps);
	const alliesLocked = snapshot.players.filter((player) => player.teamId === "Ally" && player.selection === "locked").length;
	const secondsLeft = useSecondsLeft(isPregame ? snapshot.match?.phaseEndsAt : undefined);
	const lockByPlayer = useMemo(
		() => new Map((snapshot.events ?? []).map((event) => [event.playerId.toLowerCase(), event])),
		[snapshot.events],
	);
	return (
		<div className="flex flex-col gap-3.5">
			{/*
			 * One banner instead of a summary card plus counters: map art, phase,
			 * the agent-select countdown or the live score, lock counts, and both
			 * teams' average rank on one bar.
			 */}
			<section
				data-live-banner=""
				className="relative overflow-hidden rounded-[12px] border border-(--border) bg-(--control)"
				aria-label={t("liveGame.matchContext")}
			>
				{(mapSplashArt ?? mapArt) && (
					<img src={(mapSplashArt ?? mapArt)!} alt="" aria-hidden="true" className="absolute inset-0 size-full object-cover" />
				)}
				<div aria-hidden="true" className="absolute inset-0 bg-[linear-gradient(105deg,rgba(12,12,14,0.95)_38%,rgba(12,12,14,0.5))]" />
				<div className="relative flex items-center gap-4 px-4 pb-3 pt-3.5">
					<div className="min-w-0 flex-1">
						<p className="flex items-center gap-1.5 text-[10px] font-semibold uppercase tracking-[0.08em] text-white/65">
							<span className="h-1.5 w-1.5 rounded-full bg-(--accent-selected) animate-pulse motion-reduce:animate-none" aria-hidden="true" />
							{[stateLabel, queue].filter(Boolean).join(" · ")}
						</p>
						<h2 className="mt-0.5 truncate text-[24px] font-extrabold uppercase leading-tight tracking-[0.06em] text-white">
							{map || <span aria-label={t("liveGame.unavailable")}>—</span>}
						</h2>
						<div className="mt-2 flex flex-wrap items-center gap-1.5">
							{isPregame && (
								<span data-allies-locked="" className="rounded-full border border-(--accent-border) bg-(--accent-soft) px-2 py-0.5 text-[10px] font-medium text-(--accent-selected)">
									{t("liveGame.alliesLocked", { count: alliesLocked, total: allyCount })}
								</span>
							)}
							{isPregame && typeof snapshot.match?.enemyLockCount === "number" && (
								<span className="rounded-full border border-white/15 bg-black/30 px-2 py-0.5 text-[10px] text-white/75">
									{t("liveGame.enemiesLocked", { count: snapshot.match.enemyLockCount, total: snapshot.match.enemyTeamSize ?? 5 })}
								</span>
							)}
							{parties > 0 && (
								<span className="rounded-full border border-white/15 bg-black/30 px-2 py-0.5 text-[10px] text-white/75">
									{t("liveGame.partiesCount", { count: parties })}
								</span>
							)}
							{!isPregame && (
								<span className="rounded-full border border-white/15 bg-black/30 px-2 py-0.5 text-[10px] text-white/75">
									{t("liveGame.rosterCount", { count: snapshot.players.length })}
								</span>
							)}
						</div>
					</div>
					{isPregame && secondsLeft !== null ? (
						<div data-countdown="" className="shrink-0 text-right">
							<p className="text-[10px] font-bold uppercase tracking-[0.12em] text-white/60">{t("liveGame.timeLeft")}</p>
							<p className={`text-[30px] font-extrabold leading-none [font-variant-numeric:tabular-nums] ${secondsLeft <= 10 ? "text-(--signal-neg)" : "text-white"}`}>
								{Math.floor(secondsLeft / 60)}:{String(secondsLeft % 60).padStart(2, "0")}
							</p>
						</div>
					) : snapshot.state === "coregame" && snapshot.match?.score ? (
						<div data-live-score="" className="shrink-0 text-right">
							<p className="text-[10px] font-bold uppercase tracking-[0.12em] text-white/60">
								{t("liveGame.roundNumber", { round: snapshot.match.score.ally + snapshot.match.score.enemy + 1 })}
							</p>
							<p className="text-[30px] font-extrabold leading-none [font-variant-numeric:tabular-nums]">
								<span style={{ color: teamMeta(self ?? "Ally", t).color }}>{snapshot.match.score.ally}</span>
								<span className="text-white/50">–</span>
								<span className="text-(--signal-neg)">{snapshot.match.score.enemy}</span>
							</p>
						</div>
					) : null}
					<div className="flex shrink-0 flex-col items-end gap-1.5 self-start">
						<div className="flex items-center gap-1.5">
							{matchup && (
								<button
									type="button"
									onClick={() => setSummaryExpanded((current) => !current)}
									aria-expanded={summaryExpanded}
									aria-controls={summaryId}
									aria-label={t(summaryExpanded ? "liveGame.collapseSummary" : "liveGame.expandSummary")}
									className={`flex h-8 items-center gap-1.5 rounded-[8px] border px-2.5 text-[11px] font-medium backdrop-blur-sm transition-colors motion-reduce:transition-none focus-visible:outline-none focus-visible:shadow-[0_0_0_2px_var(--accent-soft)] ${
										summaryExpanded
											? "border-(--accent-border) bg-(--accent-soft) text-(--accent-selected)"
											: "border-white/15 bg-black/35 text-white/85 hover:bg-black/55"
									}`}
								>
									{t("liveGame.matchup")}
									<FaChevronDown className={`h-2.5 w-2.5 transition-transform motion-reduce:transition-none ${summaryExpanded ? "rotate-180" : ""}`} />
								</button>
							)}
							<button
								type="button"
								onClick={onRefresh}
								disabled={refreshing}
								aria-label={t(refreshing ? "liveGame.refreshing" : "liveGame.refresh")}
								title={t(refreshing ? "liveGame.refreshing" : "liveGame.refresh")}
								className="press-tile grid h-8 w-8 place-items-center rounded-[8px] border border-white/15 bg-black/35 text-white/85 backdrop-blur-sm transition-colors hover:bg-black/55 disabled:opacity-40 focus-visible:outline-none focus-visible:shadow-[0_0_0_2px_var(--accent-soft)] motion-reduce:transition-none"
							>
								<FaArrowRotateRight className={`h-3 w-3 ${refreshing ? "animate-spin motion-reduce:animate-none" : ""}`} />
							</button>
						</div>
					</div>
				</div>

				{/* Average rank of the two teams on one bar, ally side first. */}
				{shownTeams.length === 2 && (
					<div data-rank-bar="" className="relative flex items-center gap-3 border-t border-white/10 bg-black/30 px-4 py-2 text-[11px]">
						<span className="shrink-0 text-white/55">{t("liveGame.teamAverage")}</span>
						{(() => {
							const [mine, theirs] = shownTeams.map((team) => (team.averageTier != null ? Math.round(team.averageTier) : null));
							const share = mine && theirs ? Math.min(85, Math.max(15, (mine / (mine + theirs)) * 100)) : 50;
							return (
								<>
									<span className="shrink-0 font-semibold" style={mine ? { color: tierColor(mine) } : undefined}>
										{mine ? tierName(mine) : "—"}
									</span>
									<span aria-hidden="true" className="flex h-1.5 min-w-12 flex-1 overflow-hidden rounded-full">
										<span style={{ width: `${share}%`, background: teamMeta(shownTeams[0]!.id, t).color }} />
										<span className="flex-1" style={{ background: teamMeta(shownTeams[1]!.id, t).color }} />
									</span>
									<span className="shrink-0 font-semibold" style={theirs ? { color: tierColor(theirs) } : undefined}>
										{theirs ? tierName(theirs) : "—"}
									</span>
								</>
							);
						})()}
					</div>
				)}

				{refreshError && (
					<div role="status" className="relative flex items-center justify-between gap-3 border-t border-(--signal-neg)/20 bg-(--signal-neg)/15 px-4 py-2 text-[11px] text-(--signal-neg)">
						<span className="truncate">{refreshError}</span>
						<button type="button" onClick={onRefresh} className="shrink-0 underline underline-offset-2 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-(--signal-neg)">{t("liveGame.retry")}</button>
					</div>
				)}
				{isPregame && enemyCount === 0 && (
					<div role="status" className="relative border-t border-(--signal-warn)/20 bg-(--signal-warn)/15 px-4 py-2 text-[11px] text-(--signal-warn)">
						{t(snapshot.match?.enemiesHidden ? "liveGame.enemyRosterHidden" : "liveGame.enemyRosterUnavailable")}
					</div>
				)}
				{matchup && (
					<div id={summaryId} hidden={!summaryExpanded} className="relative bg-(--surface)">
						<LiveTeamMatchup matchup={matchup} mode={recentMode} />
					</div>
				)}
			</section>

			{/* No scroll box of its own: the page scrolls, and the header sticks to its top. */}
			<section className="@container rounded-[12px] border border-(--border) bg-(--surface)" aria-label={t("liveGame.players")}>
				<div className={`sticky top-0 z-10 grid ${ROSTER_COLUMNS} gap-2 rounded-t-[12px] border-b border-(--line) bg-(--panel-raised) py-2 pr-3 pl-[15px] text-[9px] uppercase tracking-widest text-(--text-muted)`}>
					<span>{t("matches.player")}</span><span className="hidden @min-[63rem]:block">{t("liveGame.detectedParties")}</span><span>{t("liveGame.current")}</span><span>{t("liveGame.rr")}</span><span className="hidden @min-[51rem]:block">{t("liveGame.peak")}</span><span>{t("liveGame.kd")}</span><span>{t("liveGame.winRate")}</span><span className="hidden @min-[51rem]:block">{t("liveGame.acs")}</span><span className="hidden @min-[51rem]:block">{t("liveGame.dpr")}</span><span className="hidden @min-[63rem]:block">{t("liveGame.skins")}</span><span />
				</div>
				{teams.map(([teamId, players]) => {
					const meta = teamMeta(teamId, t);
					return (
						<div key={teamId}>
							<div className="flex items-center gap-2 border-b border-(--line) bg-(--background)/40 px-3 py-2">
								<span className="h-2 w-2 rounded-full" style={{ background: meta.color }} />
								<h2 className="text-[10px] font-bold uppercase tracking-widest" style={{ color: meta.color }}>{meta.label}</h2>
								<span className="ml-auto text-[10px] tabular-nums text-(--text-muted)">{players.length}</span>
							</div>
							{groupPlayersByParty(players).map((player) => (
								<PlayerRow
									key={player.puuid}
									player={player}
									assets={assets}
									stats={recent[livePlayerStatsKey(player.puuid)]}
									expanded={expanded === player.puuid}
									onToggle={() => setExpanded((current) => current === player.puuid ? null : player.puuid)}
									teamLabel={meta.label}
									recentMode={recentMode}
									inMatch={inMatch}
									agentFallback={agentFallback}
									encounters={encounters}
									// Agent select: every ally. In the match: allies whose lock was seen.
									showLock={isPregame ? player.teamId === "Ally" : lockByPlayer.has(player.puuid.toLowerCase())}
									lock={lockByPlayer.get(player.puuid.toLowerCase())}
								/>
							))}
						</div>
					);
				})}
			</section>
		</div>
	);
};
