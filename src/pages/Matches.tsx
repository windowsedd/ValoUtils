import { MatchAiPanel } from "@/components/match-ai-panel";
import { invoke } from "@tauri-apps/api/core";
import { formatDpr } from "@/components/match-dpr";
import {
	MatchScoreboard,
	formatDateTime,
	useMatchAssets,
	useMatchDetails,
	type MatchAssets,
} from "@/components/match-scoreboard";
import { openPlayerPage } from "@/util/deep-links";
import { LoginRequiredPanel } from "@/components/login-required-panel";
import { PageHeader, SectionCard, pageBodyClass } from "@/components/section-card";
import { rateLimitedSeconds } from "@/util/rate-limit";
import { localize } from "@/util/valorant-assets";
import type { MatchDetails, MatchListEntry, MatchListResponse } from "@/types/matches";
import { mapIcon, mapName } from "@/util/valorant-maps";
import { queueAccent, queueLabel } from "@/util/valorant-queues";
import { useEffect, useMemo, useRef, useState, type ComponentProps } from "react";
import { useTranslation } from "react-i18next";
import { LuChevronDown, LuChevronLeft, LuChevronRight, LuHistory } from "react-icons/lu";
import { SelectMenu } from "@/components/select-menu";
import { MATCH_SORTS, sortMatches, type MatchSort } from "./matches/match-sort";

const PAGE_SIZE = 20;
const SORT_STORAGE_KEY = "valoutils.matches.sort";
const QUEUE_STORAGE_KEY = "valoutils.matches.queue";
/** Game modes the history can be filtered to; "" is every mode. */
const QUEUE_FILTERS = ["", "competitive", "unrated", "swiftplay", "spikerush", "deathmatch", "hurm", "ggteam", "premier"] as const;
type QueueFilter = (typeof QUEUE_FILTERS)[number];

const readStoredQueue = (): QueueFilter => {
	try {
		const stored = localStorage.getItem(QUEUE_STORAGE_KEY) ?? "";
		return (QUEUE_FILTERS as readonly string[]).includes(stored) ? (stored as QueueFilter) : "";
	} catch {
		return "";
	}
};

/** The last sort is a per-viewer convenience; storage may be unavailable. */
const readStoredSort = (): MatchSort => {
	try {
		const stored = localStorage.getItem(SORT_STORAGE_KEY);
		return MATCH_SORTS.includes(stored as MatchSort) ? (stored as MatchSort) : "newest";
	} catch {
		return "newest";
	}
};

const pagerButton =
	"grid size-8 place-items-center rounded-[6px] border border-(--border) bg-(--control) text-(--text-secondary) transition-colors hover:bg-(--surface-hover) hover:text-(--text-primary) disabled:cursor-not-allowed disabled:opacity-40";

// Use the panel width: the app rail and page padding can leave much less room
// than a viewport breakpoint implies. Headers and cells share these thresholds.
const matchListGrid =
	"grid w-full min-w-0 items-center gap-x-2 px-3 " +
	"grid-cols-[6.75rem_3.5rem_minmax(0,1fr)_0.75rem] " +
	"@min-[40rem]:grid-cols-[6.75rem_3.5rem_minmax(0,1fr)_1.75rem_5.5rem_9.5rem_0.75rem] " +
	"@min-[54rem]:grid-cols-[6.75rem_3.5rem_minmax(0,1fr)_1.75rem_5.5rem_3rem_3rem_2rem_3.25rem_9.5rem_0.75rem]";

const MatchListHeader = () => {
	const { t } = useTranslation();
	return (
		<div
			className={`${matchListGrid} py-1.5 text-[10px] font-medium uppercase tracking-widest text-(--text-muted)`}
			data-match-list-headers=""
		>
			<span>{t("matches.mode")}</span>
			<span className="col-span-2">{t("matches.map")}</span>
			<span className="hidden @min-[40rem]:block" title={t("matches.agent")} />
			<span className="hidden text-right @min-[40rem]:block">{t("matches.kda")}</span>
			<span className="hidden text-right @min-[54rem]:block" title={t("matches.acs")}>
				{t("matches.acs")}
			</span>
			<span className="hidden text-right @min-[54rem]:block" title={t("matches.dpr")}>
				{t("matches.dpr")}
			</span>
			<span className="hidden text-right @min-[54rem]:block" title={t("matches.firstBloods")}>
				{t("matches.fb")}
			</span>
			<span className="hidden text-right @min-[54rem]:block" title={t("matches.headshot")}>
				{t("matches.hs")}
			</span>
			<span className="hidden text-right @min-[40rem]:block">{t("matches.started")}</span>
			<span />
		</div>
	);
};

const MatchCard = ({
	entry,
	details,
	loading,
	error,
	expanded,
	onToggle,
	assets,
	onPlayerSelect,
	aiText,
	onAiResult,
	aiPending,
	onAiStart,
	onAiFinish,
}: {
	aiPending: boolean;
	onAiStart: () => boolean;
	onAiFinish: () => void;
	aiText?: string;
	onAiResult: (text: string) => void;
	entry: MatchListEntry;
	details?: MatchDetails;
	loading: boolean;
	error?: string;
	expanded: boolean;
	onToggle: () => void;
	assets: MatchAssets;
	onPlayerSelect: NonNullable<ComponentProps<typeof MatchScoreboard>["onPlayerSelect"]>;
}) => {
	const { t } = useTranslation();
	const self = details?.players.find((p) => p.isSelf);
	const map = details ? mapName(details.mapId, assets.maps) : "";
	const thumb = details ? mapIcon(details.mapId, assets.maps) : null;
	const agent = self ? assets.agents.get(self.characterId.toLowerCase()) : undefined;
	const scoreTeams = (details?.teams ?? []).filter((team) => team.teamId === "Red" || team.teamId === "Blue");
	const myTeam = self ? scoreTeams.find((team) => team.teamId === self.teamId) : undefined;
	const theirTeam = scoreTeams.find((team) => team.teamId !== myTeam?.teamId);
	const won = myTeam?.won;
	const resultAccent =
		won === true ? "var(--signal-pos)" : won === false ? "var(--signal-neg)" : "var(--text-muted)";

	return (
		<div
			className="overflow-hidden rounded-[8px] border border-(--line) bg-(--panel-raised)"
			/* Result as a stripe as well as a colour — the score alone encodes
			   win/loss in hue only, which disappears for a colour-blind reader. */
			style={{ borderLeft: `3px solid ${resultAccent}` }}
			data-match-result={won === true ? "win" : won === false ? "loss" : undefined}
		>
			<button
				onClick={onToggle}
				aria-expanded={expanded}
				className={`${matchListGrid} py-2.5 text-left transition-colors hover:bg-(--surface-hover)`}
			>
				<span
					className={`truncate rounded-[5px] border px-1.5 py-0.5 text-[10px] font-medium uppercase tracking-widest ${queueAccent(entry.queueId)}`}
				>
					{queueLabel(entry.queueId)}
				</span>
				{thumb ? (
					<img src={thumb} alt="" className="w-14 h-8 rounded object-cover" />
				) : (
					<span className="h-8 w-14 rounded bg-(--control)" />
				)}
				<span className="flex min-w-0 items-baseline gap-2">
					<span className="truncate text-[12px] font-medium text-(--text-primary)">{map || "—"}</span>
					{myTeam && theirTeam && (
						<span className="flex shrink-0 items-baseline gap-1.5">
							{/*
							 * The word is the only non-colour cue for the result, but it is
							 * also the widest thing competing with the map name. Kept from
							 * the full statistics layout where the panel has room; below that the score colour and
							 * the row's left stripe carry it.
							 */}
							<span
								className="hidden text-[10px] font-semibold uppercase @min-[54rem]:inline"
								style={{ color: resultAccent }}
							>
								{won === true ? t("matches.victory") : won === false ? t("matches.defeat") : "—"}
							</span>
							<span className="text-[12px] font-semibold tabular-nums">
								<span style={{ color: resultAccent }}>{myTeam.roundsWon}</span>
								<span className="text-(--text-muted)">-</span>
								<span className="text-(--text-secondary)">{theirTeam.roundsWon}</span>
							</span>
						</span>
					)}
				</span>
				{agent?.icon ? (
					<img
						src={agent.icon}
						alt={localize(agent.name)}
						title={localize(agent.name)}
						className="hidden h-7 w-7 rounded @min-[40rem]:block"
					/>
				) : (
					<span className="hidden h-7 w-7 @min-[40rem]:block" />
				)}
				{self ? (
					<>
						<span className="hidden text-right text-[11px] tabular-nums text-(--text-primary) @min-[40rem]:block">
							{self.kills} / {self.deaths} / {self.assists}
						</span>
						<span className="hidden text-right text-[11px] tabular-nums text-(--text-muted) @min-[54rem]:block" title={t("matches.acs")}>
							{self.acs}
						</span>
						<span className="hidden text-right text-[11px] tabular-nums text-(--text-muted) @min-[54rem]:block" title={t("matches.dpr")}>
							{formatDpr(self)}
						</span>
						<span className="hidden text-right text-[11px] tabular-nums text-(--text-muted) @min-[54rem]:block" title={t("matches.firstBloods")}>
							{self.firstBloods ?? 0}
						</span>
						<span className="hidden text-right text-[11px] tabular-nums text-(--text-muted) @min-[54rem]:block" title={t("matches.headshot")}>
							{self.headshotPercent.toFixed(0)}%
						</span>
					</>
				) : (
					<>
						<span className="hidden @min-[40rem]:block" />
						<span className="hidden @min-[54rem]:block" />
						<span className="hidden @min-[54rem]:block" />
						<span className="hidden @min-[54rem]:block" />
						<span className="hidden @min-[54rem]:block" />
					</>
				)}
				<span title={formatDateTime(entry.startMillis)} className="hidden truncate text-right text-[11px] tabular-nums text-(--text-muted) @min-[40rem]:block">
					{formatDateTime(entry.startMillis)}
				</span>
				<LuChevronDown className={`justify-self-end text-[11px] text-(--text-muted) transition-transform ${expanded ? "rotate-180" : ""}`} />
			</button>

			{expanded && (
				<div className="border-t border-(--line) px-3 py-3">
					{details && self && <MatchAiPanel details={details} assets={assets} text={aiText} onResult={onAiResult} pending={aiPending} onStart={onAiStart} onFinish={onAiFinish} />}
					<MatchScoreboard details={details} assets={assets} loading={loading} error={error} onPlayerSelect={onPlayerSelect} />
				</div>
			)}
		</div>
	);
};

const Matches = () => {
	const { t } = useTranslation();
	const [entries, setEntries] = useState<MatchListEntry[]>([]);
	// Bumped when the login panel sees a Riot Client appear, so the fetch
	// below re-runs without the user having to leave and re-enter the page.
	const [reloadKey, setReloadKey] = useState(0);
	const [total, setTotal] = useState(0);
	const [expanded, setExpanded] = useState<Set<string>>(new Set());
	const [loading, setLoading] = useState(true);
	const [error, setError] = useState<string | null>(null);
	const [loginRequired, setLoginRequired] = useState(false);
	/** Page of the match history, 0 = newest. Riot pages by start index. */
	const [page, setPage] = useState(0);
	/** A page change in flight: the old page stays on screen, dimmed. */
	const [pageLoading, setPageLoading] = useState(false);
	const [sort, setSort] = useState<MatchSort>(readStoredSort);
	/** Game mode filter; Riot filters the history, so paging counts only that mode. */
	const [queue, setQueue] = useState<QueueFilter>(readStoredQueue);

	const [aiResults, setAiResults] = useState<Record<string, string>>({});
	const aiPendingRef = useRef(new Set<string>());
	const [aiPending, setAiPending] = useState(new Set<string>());
	const { details, errors, pending, ensure, prefetch } = useMatchDetails();
	const assets = useMatchAssets(Object.values(details));

	useEffect(() => {
const applyResponse = (message: any) => {
			const res = message as MatchListResponse;
			setLoading(false);
			setPageLoading(false);
			if (!res.success) {
				setLoginRequired(res.code === "loginRequired");
				const throttled = rateLimitedSeconds(res);
				setError(
					throttled === null
						? res.error ?? t("matches.failedToLoad")
						: t("common.rateLimited", { seconds: throttled }),
				);
				return;
			}
			setLoginRequired(false);
			setError(null);
			setEntries(res.matches);
			setTotal(res.total);
		};

		let active = true;

		invoke<any>("match_list", { args: [page * PAGE_SIZE, PAGE_SIZE, queue] }).then(reply => { if (active) applyResponse(reply); }).catch(error => { if (active) applyResponse({ success: false, error: String(error) }); });

		return () => { active = false; };
}, [t, reloadKey, page, queue]);

	useEffect(() => {
		const ids = entries.map((e) => e.matchId).filter(Boolean);
		if (ids.length) prefetch(ids);
	}, [entries, prefetch]);

	const pageCount = Math.max(1, Math.ceil(total / PAGE_SIZE));
	const goToPage = (next: number) => {
		if (next < 0 || next >= pageCount || next === page || pageLoading) return;
		setPageLoading(true);
		setPage(next);
		invoke("analytics_track", { args: ["matches:page", JSON.stringify({ page: next })] }).catch(() => {});
	};
	const chooseQueue = (next: QueueFilter) => {
		if (next === queue) return;
		setPageLoading(true);
		setPage(0);
		setQueue(next);
		try {
			localStorage.setItem(QUEUE_STORAGE_KEY, next);
		} catch {
			/* Remembering the filter is a convenience. */
		}
		invoke("analytics_track", { args: ["matches:queue", JSON.stringify({ queue: next || "all" })] }).catch(() => {});
	};
	const chooseSort = (next: MatchSort) => {
		setSort(next);
		try {
			localStorage.setItem(SORT_STORAGE_KEY, next);
		} catch {
			/* Remembering the sort is a convenience. */
		}
	};
	const sorted = useMemo(() => sortMatches(entries, details, sort), [entries, details, sort]);
	const firstShown = entries.length ? page * PAGE_SIZE + 1 : 0;
	const lastShown = page * PAGE_SIZE + entries.length;

	const toggle = (matchId: string) => {
		setExpanded((prev) => {
			const next = new Set(prev);
			if (next.has(matchId)) next.delete(matchId);
			else next.add(matchId);
			return next;
		});
		ensure(matchId);
	};

	return (
		<div className="h-full flex flex-col animate-fade-in">
			<PageHeader
				icon={<LuHistory className="text-lg" />}
				title={t("matches.title")}
				subtitle={total ? t("matches.count", { count: total }) : undefined}
			/>

			<div className={pageBodyClass}>
				{loading && (
					<div className="flex flex-1 items-center justify-center text-[12px] text-(--text-muted)">{t("matches.loading")}</div>
				)}

				{!loading && loginRequired && (
					<LoginRequiredPanel
						onRetry={() => setReloadKey((key) => key + 1)}
						icon={<LuHistory />}
						title={t("matches.loginRequired")}
						description={t("matches.loginRequiredDesc")}
					/>
				)}

				{!loading && error && !loginRequired && (
					<div className="panel px-4 py-3">
						<p className="text-[12px] font-semibold text-(--signal-neg)">{t("matches.failedToLoad")}</p>
						<p className="mt-0.5 text-[11px] text-(--text-muted)">{error}</p>
					</div>
				)}

				{!loading && !error && !loginRequired && (
					<SectionCard
						title={t("matches.recentMatches")}
						className="@container min-w-0"
						right={
							<div className="flex items-center gap-2">
								<SelectMenu
									ariaLabel={t("matches.modeFilter")}
									value={queue}
									onChange={chooseQueue}
									disabled={pageLoading}
									className="h-8 min-w-32 rounded-[6px] border border-(--border) bg-(--control) px-2 text-[12px] text-(--text-primary) outline-none focus-visible:border-(--accent) focus-visible:shadow-[0_0_0_2px_var(--accent-soft)]"
									options={QUEUE_FILTERS.map((option) => ({ value: option, label: option ? queueLabel(option) : t("matches.allModes") }))}
								/>
								<SelectMenu
									ariaLabel={t("matches.sortBy")}
									value={sort}
									onChange={chooseSort}
									className="h-8 min-w-32 rounded-[6px] border border-(--border) bg-(--control) px-2 text-[12px] text-(--text-primary) outline-none focus-visible:border-(--accent) focus-visible:shadow-[0_0_0_2px_var(--accent-soft)]"
									options={MATCH_SORTS.map((option) => ({ value: option, label: t(`matches.sort_${option}`) }))}
								/>
								{/* Riot pages the history newest first: left is newer, right is older. */}
								<span data-match-range="" className="hidden whitespace-nowrap text-[11px] tabular-nums text-(--text-muted) @min-[30rem]:inline">
									{t("matches.range", { from: firstShown, to: lastShown, total })}
								</span>
								<button
									type="button"
									className={pagerButton}
									onClick={() => goToPage(page - 1)}
									disabled={page === 0 || pageLoading}
									aria-label={t("matches.newerPage")}
									title={t("matches.newerPage")}
								>
									<LuChevronLeft aria-hidden="true" />
								</button>
								<button
									type="button"
									className={pagerButton}
									onClick={() => goToPage(page + 1)}
									disabled={page >= pageCount - 1 || pageLoading}
									aria-label={t("matches.olderPage")}
									title={t("matches.olderPage")}
								>
									<LuChevronRight aria-hidden="true" />
								</button>
							</div>
						}
					>
						{entries.length === 0 ? (
							<div className="flex flex-col items-center justify-center gap-2 py-10 text-(--text-muted)">
								<LuHistory className="text-4xl opacity-30" />
								<p className="text-sm">{queue ? t("matches.noMatchesInMode") : t("matches.noMatches")}</p>
							</div>
						) : (
							<>
							<MatchListHeader />
							<div
								aria-busy={pageLoading}
								data-match-page={page}
								className={`flex flex-col transition-opacity ${pageLoading ? "pointer-events-none opacity-50" : ""}`}
							>
							{sorted.map((entry) => (
								<MatchCard
									key={entry.matchId}
									entry={entry}
									details={details[entry.matchId]}
									loading={pending.has(entry.matchId)}
									error={errors[entry.matchId]}
									expanded={expanded.has(entry.matchId)}
									onToggle={() => toggle(entry.matchId)}
									assets={assets}
									onPlayerSelect={openPlayerPage}
                                    aiText={aiResults[entry.matchId]}
                                    aiPending={aiPending.has(entry.matchId)}
                                    onAiStart={() => {
                                        if (aiPendingRef.current.has(entry.matchId)) return false;
                                        aiPendingRef.current.add(entry.matchId);
                                        setAiPending(new Set(aiPendingRef.current));
                                        return true;
                                    }}
                                    onAiFinish={() => {
                                        aiPendingRef.current.delete(entry.matchId);
                                        setAiPending(new Set(aiPendingRef.current));
                                    }}
                                    onAiResult={text => setAiResults(previous => ({ ...previous, [entry.matchId]: text }))}
								/>
							))}
							</div>
							{sort !== "newest" && sort !== "oldest" && (
								<p className="px-1 pt-1 text-[10px] text-(--text-muted)">{t("matches.sortPageHint")}</p>
							)}
							</>
						)}
					</SectionCard>
				)}
			</div>
		</div>
	);
};

export default Matches;
