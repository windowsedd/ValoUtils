import { dateLocale } from "@/util/date-locale";
import { InlineLoading } from "@/components/loading";
import { reportIpcError } from "@/util/ipc";
import { listenEvent } from "@/util/ipc";
import { invoke } from "@tauri-apps/api/core";
import type { MatchDetails, MatchDetailsResponse, MatchPlayer } from "@/types/matches";
import { rateLimitedSeconds } from "@/util/rate-limit";
import {
	getMaps,
	getSeasonLabels,
	getTiers,
	localize,
	type AgentAsset,
	type MapAsset,
	type TierAsset,
} from "@/util/valorant-assets";
import { tierName } from "@/util/valorant-ranks";
import { useAgentAssets } from "@/util/use-agent-assets";
import { Fragment, useCallback, useEffect, useMemo, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { LuCheck, LuCopy, LuFingerprint, LuIdCard } from "react-icons/lu";
import { MatchPlayerDuels } from "./match-player-duels";
import { toast } from "@/util/toast";
import {
	ContextMenu,
	ContextMenuContent,
	ContextMenuItem,
	ContextMenuLabel,
	ContextMenuTrigger,
} from "@/components/ui/context-menu";
import { MatchAccuracy } from "./match-accuracy-panel";
import { formatDpr } from "./match-dpr";
import { isMatchPlayerHighlighted } from "./match-player-highlight";
import { matchPlayerSubtitle } from "./match-player-subtitle";
import { scoreboardPlayerInteraction } from "./match-scoreboard-selection";
import { MatchTimelinePanel } from "./match-timeline";
import { EncounterBadge } from "./encounter-badge";
import { matchPartyNumbers } from "./match-parties";
import { partyColor } from "./live-game/party-accent";
import { encounterFor, useEncounters, type Encounters } from "@/util/encounters";

/** CDN lookups every match view needs. Each getter memoises at module scope. */
export type MatchAssets = {
	agents: Map<string, AgentAsset>;
	tiers: Map<number, TierAsset>;
	maps: Map<string, MapAsset>;
	seasons: Map<string, string>;
};

/** `details` are the loaded matches, whose agents must resolve to an asset. */
export const useMatchAssets = (details: Iterable<MatchDetails | undefined> = []): MatchAssets => {
	const [assets, setAssets] = useState<Omit<MatchAssets, "agents">>({
		tiers: new Map(),
		maps: new Map(),
		seasons: new Map(),
	});
	useEffect(() => {
		let cancelled = false;
		Promise.all([getTiers(), getMaps(), getSeasonLabels()]).then(([tiers, maps, seasons]) => {
			if (!cancelled) setAssets({ tiers, maps, seasons });
		});
		return () => {
			cancelled = true;
		};
	}, []);
	const agents = useAgentAssets([...details].flatMap((match) => match?.players.map((player) => player.characterId) ?? []));
	return useMemo(() => ({ ...assets, agents }), [assets, agents]);
};

/**
 * Lazy per-match detail loader. Raw match documents are ~830 KB, so nothing is
 * fetched until a card is opened; the backend reduces them to a scoreboard and
 * caches by match id, and results are kept here too (matches never change).
 */
export const useMatchDetails = () => {
	const { t } = useTranslation();
	const [details, setDetails] = useState<Record<string, MatchDetails>>({});
	const [errors, setErrors] = useState<Record<string, string>>({});
	const [pending, setPending] = useState<Set<string>>(new Set());
	/*
	 * Mirrors of `details` and `pending` that `ensure` reads, so it keeps one
	 * identity. When it depended on that state, every failed reply made a new
	 * `ensure`, and callers that run it in an effect (`[matchId, ensure]`)
	 * fetched again at once: a signed-out History scoreboard flipped between
	 * loading and the error forever, shaking the chat under it.
	 */
	const loadedIds = useRef(new Set<string>());
	const inFlightIds = useRef(new Set<string>());

	// One long-lived listener keyed by match id, rather than a one-shot handler
	// per request: `match:summaries` pushes many matches down this same channel,
	// and several cards can be in flight at once.
	const onMatchDetails = useCallback((message: MatchDetailsResponse) => {
			const res = message as MatchDetailsResponse;
			const id = res.success ? res.match.matchId : res.matchId;
			if (!id) return;
			inFlightIds.current.delete(id);
			if (res.success) {
                loadedIds.current.add(id);
                setDetails((prev) => (prev[id] ? prev : { ...prev, [id]: res.match }));
                setErrors((prev) => { const next = { ...prev }; delete next[id]; return next; });
            }
			else {
				// A spent request budget is a pause, not a broken match: say when
				// it is worth opening the card again rather than showing the
				// gate's refusal.
				const throttled = rateLimitedSeconds(res);
				// Riot Client closed or signed out: say what to do, not the raw error.
				const message =
					throttled !== null
						? t("common.rateLimited", { seconds: throttled })
						: "code" in res && res.code === "loginRequired"
							? t("matches.loginRequiredDesc")
							: res.error ?? t("matches.failedToLoad");
				setErrors((prev) => ({ ...prev, [id]: message }));
			}
			setPending((prev) => {
				if (!prev.has(id)) return prev;
				const next = new Set(prev);
				next.delete(id);
				return next;
			});
		}, [t]);

	/** Fetch one match; already-loaded or in-flight ids are no-ops. A failed id is
	 *  fetched again only when called again (a Retry), never on its own. `savedOwner`
	 *  also finds the copy saved for that account, so History works signed out. */
	const ensure = useCallback((matchId: string, savedOwner?: string) => {
			if (!matchId || loadedIds.current.has(matchId) || inFlightIds.current.has(matchId)) return;
			inFlightIds.current.add(matchId);
			setPending((prev) => new Set(prev).add(matchId));
			// A retry shows loading again rather than the previous failure.
			setErrors((prev) => {
				if (!(matchId in prev)) return prev;
				const next = { ...prev };
				delete next[matchId];
				return next;
			});
			invoke<MatchDetailsResponse>("match_details", { args: savedOwner ? [matchId, savedOwner] : [matchId] }).then(onMatchDetails).catch(error => onMatchDetails({ success: false, matchId, error: String(error) }));
		}, [onMatchDetails]);

	useEffect(() => {

		const stopMatchDetails = listenEvent("match:details", onMatchDetails);
		return () => stopMatchDetails();
	}, [onMatchDetails]);

	/**
	 * Warm a whole list. Results arrive one at a time on `match:details`, so
	 * rows fill in progressively instead of blocking on the slowest match.
	 */
	const prefetch = useCallback(
		(matchIds: string[]) => {

			const wanted = matchIds.filter((id) => id && !details[id] && !errors[id] && !pending.has(id));
			if (wanted.length === 0) return;
			for (const id of wanted) inFlightIds.current.add(id);
			setPending((prev) => {
				const next = new Set(prev);
				for (const id of wanted) next.add(id);
				return next;
			});
			const fail = (ids: string[], error: string) => {
                for (const matchId of ids) onMatchDetails({ success: false, matchId, error });
            };
            invoke<{ success: boolean; delivered?: string[]; error?: string }>("match_summaries", { args: [wanted] })
                .then(reply => fail(wanted.filter(id => !reply.delivered?.includes(id)), reply.error ?? t("matches.failedToLoad")))
                .catch(error => fail(wanted, String(error)));
		},
		[details, errors, pending, onMatchDetails, t]
	);

	return { details, errors, pending, ensure, prefetch };
};
export type MatchDetailsLoader = ReturnType<typeof useMatchDetails>;

const TEAM_COLORS: Record<string, string> = { Red: "#ff4655", Blue: "#22d3ee" };
export const teamColor = (teamId: string) => TEAM_COLORS[teamId] ?? "#6b7280";

export const formatDateTime = (ms: number) =>
	ms ? new Date(ms).toLocaleString(dateLocale(), { dateStyle: "medium", timeStyle: "short" }) : "—";

export const formatDuration = (ms: number) => {
	const total = Math.floor(ms / 1000);
	const h = Math.floor(total / 3600);
	const m = Math.floor((total % 3600) / 60);
	const s = total % 60;
	const pad = (n: number) => String(n).padStart(2, "0");
	return h > 0 ? `${h}:${pad(m)}:${pad(s)}` : `${m}:${pad(s)}`;
};

const Stat = ({ label, value, color }: { label: string; value: string; color?: string }) => (
	<div className="min-w-0 rounded-[6px] bg-(--control)/60 px-2.5 py-1.5">
		<p className="truncate text-[10px] uppercase tracking-widest text-(--text-muted)">{label}</p>
		<p className="text-sm font-semibold tabular-nums truncate" style={color ? { color } : undefined}>
			{value}
		</p>
	</div>
);

/** Copies a player's PUUID; shown on hover or keyboard focus of its row. */
const CopyPuuidButton = ({ puuid, label, copiedLabel }: { puuid: string; label: string; copiedLabel: string }) => {
	const [copied, setCopied] = useState(false);
	useEffect(() => {
		if (!copied) return;
		const timer = setTimeout(() => setCopied(false), 1500);
		return () => clearTimeout(timer);
	}, [copied]);
	return (
		<button
			type="button"
			data-copy-puuid=""
			aria-label={copied ? copiedLabel : label}
			title={copied ? copiedLabel : label}
			onClick={() => {
				invoke("clipboard_set", { args: [puuid] }).catch(reportIpcError);
				invoke("analytics_track", { args: ["scoreboard:copy-puuid"] }).catch(reportIpcError);
				setCopied(true);
			}}
			className={`press-flat grid size-6 shrink-0 place-items-center rounded-[6px] text-(--text-muted) outline-none transition-[opacity,color,background-color] hover:bg-(--surface-hover) hover:text-(--text-primary) focus-visible:opacity-100 focus-visible:shadow-[0_0_0_2px_var(--accent-soft)] group-hover:opacity-100 ${
				copied ? "opacity-100 text-(--signal-pos)" : "opacity-0"
			}`}
		>
			{copied ? <LuCheck className="size-3.5" aria-hidden="true" /> : <LuCopy className="size-3.5" aria-hidden="true" />}
		</button>
	);
};

/** Labels for the row's right-click menu. */
type RowMenuLabels = {
	copyRiotId: string;
	riotIdCopied: (riotId: string) => string;
	copyPuuid: string;
	puuidCopied: string;
	viewProfile: string;
};

const ScoreboardRow = ({ player, assets, highlighted, expanded = false, onPlayerSelect, onProfile, coachLabel, copy, menu, party, partyLabel, encounters }: {
	player: MatchPlayer;
	/** Its duels are open below it. */
	expanded?: boolean;
	menu: RowMenuLabels;
	/** Opens the player's profile (right-click menu), where the page offers one. */
	onProfile?: (player: MatchPlayer) => void;
	/** Party number when this player queued with others in this match. */
	party?: number;
	partyLabel?: string;
	encounters: Encounters | null;
	assets: MatchAssets;
	highlighted: boolean;
	onPlayerSelect?: (player: MatchPlayer) => void;
	coachLabel: string;
	/** Adds a Copy PUUID button after the row. */
	copy?: { label: string; copiedLabel: string };
}) => {
	const agent = assets.agents.get(player.characterId.toLowerCase());
	const tierIcon = player.competitiveTier > 0 ? assets.tiers.get(player.competitiveTier)?.icon : undefined;
	const interaction = scoreboardPlayerInteraction(player, onPlayerSelect);

	const content = (
		<>
			{/*
			 * One edge, and it means only "queued together" (as in Live Game). The
			 * team used to be a second line right beside it, and Blue's cyan was
			 * Party 1's cyan, so two lines read as noise; teams are now the
			 * headings above their rows.
			 */}
			<span
				aria-hidden="true"
				data-party-edge={party ?? undefined}
				className="w-[3px] self-stretch rounded-full shrink-0"
				style={{ background: party ? partyColor(String(party)) : "transparent" }}
			/>
			{agent?.icon ? (
				<img src={agent.icon} alt={localize(agent.name)} title={localize(agent.name)} className="w-7 h-7 rounded shrink-0" />
			) : (
				<span className="h-7 w-7 shrink-0 rounded bg-(--control)" />
			)}
			<div className="min-w-0 flex-1">
				<p className="flex min-w-0 items-center gap-1 text-xs font-semibold">
					<span className="truncate">
						<span className={highlighted ? "text-(--text-primary)" : "text-(--text-secondary)"}>{player.gameName || "—"}</span>
						{player.tagLine && <span className="text-(--text-muted)">#{player.tagLine}</span>}
					</span>
					{!player.isSelf && (
						<EncounterBadge encounter={encounterFor(encounters, player.subject)} recentMatches={encounters?.recentMatches ?? 0} />
					)}
				</p>
				<p className="truncate text-[10px] text-(--text-muted)">
					{matchPlayerSubtitle(player, agent ? localize(agent.name) : "", coachLabel)}
					{party && partyLabel && <span style={{ color: partyColor(String(party)) }}> · {partyLabel}</span>}
				</p>
			</div>
			{tierIcon && (
				<img src={tierIcon} alt={tierName(player.competitiveTier)} title={tierName(player.competitiveTier)} className="w-5 h-5 shrink-0" />
			)}
			<span className="w-20 shrink-0 text-right text-[11px] tabular-nums text-(--text-secondary)">
				{player.kills} / {player.deaths} / {player.assists}
			</span>
			<span className="w-12 shrink-0 text-right text-[11px] font-semibold tabular-nums text-(--text-primary)">{player.acs}</span>
			<span className="w-12 shrink-0 text-right text-[11px] tabular-nums text-(--text-muted)">{formatDpr(player)}</span>
			<span className="w-10 shrink-0 text-right text-[11px] tabular-nums text-(--text-muted)">{player.firstBloods ?? 0}</span>
			<span className="w-12 shrink-0 text-right text-[11px] tabular-nums text-(--text-muted)">{player.headshotPercent.toFixed(0)}%</span>
		</>
	);
	const className = `flex w-full items-center gap-3 rounded-lg px-2 py-1.5 text-left transition-colors ${
		highlighted ? "bg-(--accent-soft)" : expanded ? "bg-(--surface-hover)" : "hover:bg-(--surface-hover)"
	}`;

	const riotId = player.gameName ? (player.tagLine ? `${player.gameName}#${player.tagLine}` : player.gameName) : "";
	const copyValue = (value: string, done: string, event: string) => {
		invoke("clipboard_set", { args: [value] })
			.then(() => toast.success(done))
			.catch(reportIpcError);
		invoke("analytics_track", { args: [event] }).catch(reportIpcError);
	};
	/** Right click (or the context-menu key) copies the Riot ID or PUUID. */
	const withMenu = (unit: React.ReactElement) =>
		!riotId && !player.subject ? (
			unit
		) : (
			<ContextMenu>
				<ContextMenuTrigger asChild>{unit}</ContextMenuTrigger>
				<ContextMenuContent>
					<ContextMenuLabel>{riotId || player.subject}</ContextMenuLabel>
					{onProfile && player.subject && (
						<ContextMenuItem onSelect={() => onProfile(player)}>
							<LuIdCard aria-hidden="true" />
							{menu.viewProfile}
						</ContextMenuItem>
					)}
					{riotId && (
						<ContextMenuItem onSelect={() => copyValue(riotId, menu.riotIdCopied(riotId), "scoreboard:copy-riot-id")}>
							<LuCopy aria-hidden="true" />
							{menu.copyRiotId}
						</ContextMenuItem>
					)}
					{player.subject && (
						<ContextMenuItem onSelect={() => copyValue(player.subject, menu.puuidCopied, "scoreboard:copy-puuid")}>
							<LuFingerprint aria-hidden="true" />
							{menu.copyPuuid}
						</ContextMenuItem>
					)}
				</ContextMenuContent>
			</ContextMenu>
		);

	const row = interaction.selectable ? (
		<button
			type="button"
			onClick={interaction.activate}
			aria-label={interaction.label}
			aria-expanded={expanded}
			className={`${className} cursor-pointer hover:bg-(--surface-hover) focus-visible:outline-none focus-visible:shadow-[inset_0_0_0_2px_var(--accent-soft)]`}
		>
			{content}
		</button>
	) : (
		<div className={className}>{content}</div>
	);
	if (!copy || !player.subject) return withMenu(row);
	// The copy button sits beside the row, never inside a row that is itself a button.
	return withMenu(
		<div className="group flex items-center gap-1">
			<div className="min-w-0 flex-1">{row}</div>
			<CopyPuuidButton puuid={player.subject} label={copy.label} copiedLabel={copy.copiedLabel} />
		</div>,
	);
};

/**
 * Expanded match body: the highlighted player's line, the full scoreboard, and match metadata.
 * Shared by the Matches tab and the Competitive tab's match history.
 */
export const MatchScoreboard = ({
	details,
	assets,
	loading,
	error,
	highlightPuuid,
	onPlayerSelect,
	copyPuuid = false,
}: {
	details?: MatchDetails;
	assets: MatchAssets;
	loading?: boolean;
	error?: string;
	highlightPuuid?: string;
	onPlayerSelect?: (player: MatchPlayer) => void;
	/** Show a Copy PUUID button on each player's row. */
	copyPuuid?: boolean;
}) => {
	const { t } = useTranslation();
	// Hooks run before the early returns below.
	const encounters = useEncounters(details?.matchId, Boolean(details));
	const parties = useMemo(() => matchPartyNumbers(details?.players ?? []), [details]);
	// Left click opens a player's duels right under their row (click again to
	// close). Scoped to the match, so another match starts closed.
	const [open, setOpen] = useState<{ matchId: string; puuid: string } | null>(null);
	if (loading) return <InlineLoading label={t("matches.loadingDetails")} className="px-2 py-3" />;
	if (error) return <p className="px-2 py-3 text-[11px] text-(--signal-neg)">{error}</p>;
	if (!details) return null;

	const openPuuid = open?.matchId === details.matchId ? open.puuid : null;
	const self = details.players.find((player) => isMatchPlayerHighlighted(player, highlightPuuid));
	const togglePlayer = (player: MatchPlayer) => {
		const puuid = player.subject.toLowerCase();
		setOpen(openPuuid === puuid ? null : { matchId: details.matchId, puuid });
	};
	// Deathmatch gives each player their own "team", so a Red/Blue scoreline
	// would be meaningless there.
	const scoreTeams = details.teams.filter((team) => team.teamId === "Red" || team.teamId === "Blue");
	const myTeam = self ? scoreTeams.find((team) => team.teamId === self.teamId) : undefined;
	const won = myTeam?.won;
	const seasonLabel = details.seasonId ? assets.seasons.get(details.seasonId.toLowerCase()) : undefined;
	// Two real teams: rows sit under a heading per team (yours first) instead
	// of a coloured line on every row. Deathmatch stays one flat list.
	const grouped = scoreTeams.length === 2;
	const firstTeam = myTeam?.teamId ?? "Blue";
	const orderedPlayers = grouped
		? [...details.players].sort((a, b) => Number(a.teamId !== firstTeam) - Number(b.teamId !== firstTeam))
		: details.players;
	const teamHeading = (teamId: string) =>
		myTeam
			? t(teamId === myTeam.teamId ? "matches.yourTeam" : "matches.enemyTeam")
			: t(teamId === "Red" ? "matches.teamRed" : "matches.teamBlue");

	return (
		<div className="flex flex-col gap-3">
			{self && (
				<div className="flex flex-wrap items-stretch gap-2">
					{/*
					 * Your line: agent, K/D/A and result as the headline, the rest as
					 * tiles. It used to be one row of stats floating in a box stretched
					 * to the Accuracy panel's height, which read as an empty card.
					 */}
					<div
						data-match-self=""
						className="flex min-w-[min(100%,20rem)] flex-1 flex-col gap-3 rounded-[8px] border border-(--line) bg-(--surface) px-3 py-3"
					>
						<div className="flex items-center gap-3">
							{assets.agents.get(self.characterId.toLowerCase())?.icon && (
								<img src={assets.agents.get(self.characterId.toLowerCase())!.icon} alt="" className="size-11 shrink-0 rounded-[8px]" />
							)}
							<div className="min-w-0">
								<p className="text-[10px] uppercase tracking-widest text-(--text-muted)">{t("matches.kda")}</p>
								{/* Not `.tabular-nums`: its unlayered 0.94em would win over the size here. */}
								<p className="font-mono text-[19px] font-bold leading-tight tracking-tight text-(--text-primary) [font-variant-numeric:tabular-nums]">
									{self.kills} / {self.deaths} / {self.assists}
								</p>
							</div>
							<span
								className="ml-auto shrink-0 rounded-[6px] border px-2 py-0.5 text-[11px] font-semibold uppercase tracking-wider"
								style={
									won === undefined
										? undefined
										: {
												color: won ? "var(--signal-pos)" : "var(--signal-neg)",
												borderColor: won ? "color-mix(in srgb, var(--signal-pos) 40%, transparent)" : "color-mix(in srgb, var(--signal-neg) 40%, transparent)",
											}
								}
								title={t("matches.result")}
							>
								{won === undefined ? "—" : won ? t("matches.victory") : t("matches.defeat")}
							</span>
						</div>
						<div className="grid flex-1 grid-cols-[repeat(auto-fit,minmax(5.5rem,1fr))] content-end gap-1.5">
							<Stat label={t("matches.acs")} value={String(self.acs)} />
							<Stat label={t("matches.dpr")} value={formatDpr(self)} />
							<Stat label={t("matches.firstBloods")} value={String(self.firstBloods ?? 0)} />
							<Stat label={t("matches.headshot")} value={`${self.headshotPercent.toFixed(1)}%`} />
							<Stat label={t("matches.damage")} value={String(self.damage)} />
						</div>
					</div>
					<MatchAccuracy player={self} />
				</div>
			)}

			<div className="flex flex-col gap-0.5">
				{parties.size > 0 && (
					<p data-party-legend="" className="flex items-center gap-1.5 px-2 pb-1 text-[10px] text-(--text-muted)">
						<span aria-hidden="true" className="h-3 w-[3px] rounded-full" style={{ background: partyColor("1") }} />
						{t("matches.partyLegend")}
					</p>
				)}
				<div className="flex items-center gap-3 px-2 pb-1 text-[10px] uppercase tracking-widest text-(--text-muted)">
					<span className="w-[3px] shrink-0" />
					<span className="w-7 shrink-0" />
					<span className="flex-1">{t("matches.player")}</span>
					<span className="w-5 shrink-0" />
					<span className="w-20 text-right shrink-0">{t("matches.kda")}</span>
					<span className="w-12 text-right shrink-0">{t("matches.acs")}</span>
					<span className="w-12 text-right shrink-0">{t("matches.dpr")}</span>
					<span className="w-10 text-right shrink-0">{t("matches.fb")}</span>
					<span className="w-12 text-right shrink-0">{t("matches.hs")}</span>
					{copyPuuid && <span className="w-6 shrink-0" aria-hidden="true" />}
				</div>
				{orderedPlayers.map((player, index) => {
					const expanded = openPuuid === player.subject.toLowerCase();
					const heading = grouped && player.teamId !== orderedPlayers[index - 1]?.teamId
						? scoreTeams.find((team) => team.teamId === player.teamId)
						: undefined;
					return (
					<Fragment key={player.subject}>
					{heading && (
						<div data-team-heading={heading.teamId} className={`flex items-center gap-2 px-2 pb-1 text-[11px] font-semibold ${index > 0 ? "mt-2 border-t border-(--line) pt-2" : ""}`}>
							<span aria-hidden="true" className="size-2 rounded-full" style={{ background: teamColor(heading.teamId) }} />
							<span className="text-(--text-primary)">{teamHeading(heading.teamId)}</span>
							<span className="font-mono text-(--text-secondary) [font-variant-numeric:tabular-nums]">{heading.roundsWon}</span>
							<span className={`text-[10px] font-semibold uppercase tracking-wider ${heading.won ? "text-(--signal-pos)" : "text-(--text-muted)"}`}>
								{heading.won ? t("matches.teamWon") : t("matches.teamLost")}
							</span>
						</div>
					)}
					<ScoreboardRow
						player={player}
						assets={assets}
						highlighted={isMatchPlayerHighlighted(player, highlightPuuid)}
						expanded={expanded}
						onPlayerSelect={togglePlayer}
						onProfile={onPlayerSelect}
						coachLabel={t("matches.coach")}
						copy={copyPuuid ? { label: t("matches.copyPuuid"), copiedLabel: t("matches.puuidCopied") } : undefined}
						menu={{
							copyRiotId: t("matches.copyRiotId"),
							riotIdCopied: (riotId) => t("matches.riotIdCopied", { riotId }),
							copyPuuid: t("matches.copyPuuid"),
							puuidCopied: t("matches.puuidCopied"),
							viewProfile: t("matches.viewProfile"),
						}}
						party={parties.get(player.subject)}
						partyLabel={parties.has(player.subject) ? t("matches.party", { number: parties.get(player.subject) }) : undefined}
						encounters={encounters}
					/>
					{expanded && (
						<div className="mb-1 ml-5 mt-0.5 rounded-lg bg-(--surface) px-2 py-2">
							<MatchPlayerDuels
								details={details}
								player={player}
								assets={assets}
								action={
									onPlayerSelect && (
										<button
											type="button"
											onClick={() => onPlayerSelect(player)}
											className="flex h-6 shrink-0 items-center gap-1.5 rounded-[6px] border border-(--border) bg-(--control) px-2 text-[11px] font-medium text-(--text-secondary) outline-none transition-colors hover:bg-(--surface-hover) hover:text-(--text-primary) focus-visible:shadow-[0_0_0_2px_var(--accent-soft)]"
										>
											<LuIdCard className="size-3.5" aria-hidden="true" />
											{t("matches.viewProfile")}
										</button>
									)
								}
							/>
						</div>
					)}
					</Fragment>
					);
				})}
			</div>

			{details.rounds > 0 && (
				<MatchTimelinePanel
					matchId={details.matchId}
					mapId={details.mapId}
					players={details.players}
					assets={assets}
					highlightPuuid={highlightPuuid}
				/>
			)}

			<div className="flex flex-wrap gap-x-6 gap-y-1 border-t border-(--line) px-2 pt-1 text-[10px] text-(--text-muted)">
				<span>
					{t("matches.started")} {formatDateTime(details.startMillis)}
				</span>
				<span>
					{t("matches.duration")} {formatDuration(details.lengthMillis)}
				</span>
				<span>
					{t("matches.rounds")} {details.rounds}
				</span>
				{seasonLabel && (
					<span>
						{t("matches.season")} {seasonLabel}
					</span>
				)}
				{details.server && <span className="font-mono">{details.server}</span>}
				{details.gameVersion && <span className="font-mono">{details.gameVersion}</span>}
			</div>
		</div>
	);
};
