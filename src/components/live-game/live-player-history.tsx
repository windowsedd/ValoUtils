import { useEffect, useMemo, useState } from "react";
import { useTranslation } from "react-i18next";
import { LuChevronDown, LuRotateCw } from "react-icons/lu";
import { MatchScoreboard, useMatchAssets, useMatchDetails } from "@/components/match-scoreboard";
import { Button } from "@/components/ui/button";
import type { RecentMatchSummary } from "@/types/live-game";
import { openPlayerPage } from "@/util/deep-links";
import { localize } from "@/util/valorant-assets";
import { mapIcon, mapName } from "@/util/valorant-maps";
import type { LiveGameAssets } from "./use-live-game-assets";

/** Rows shown before "Show all". */
const COLLAPSED_ROWS = 5;

/**
 * A Live Game player's recent matches. Each row opens that match's full
 * scoreboard right under it (the Matches page's `match_details` request and
 * cache, with this player highlighted); nothing is fetched until a row is opened.
 * Columns follow the panel's own width, not the window's.
 */
export const LivePlayerHistory = ({ history, assets, puuid }: { history: RecentMatchSummary[]; assets: LiveGameAssets; puuid?: string }) => {
	const { t, i18n } = useTranslation();
	const [showAll, setShowAll] = useState(false);
	const [openId, setOpenId] = useState<string | null>(null);
	const { details, errors, ensure } = useMatchDetails();
	const sorted = useMemo(() => [...history].sort((a, b) => b.startMillis - a.startMillis), [history]);
	const rows = showAll ? sorted : sorted.slice(0, COLLAPSED_ROWS);
	const formatDate = (millis: number) => millis > 0
		? new Intl.DateTimeFormat(i18n.resolvedLanguage, { month: "short", day: "numeric", hour: "2-digit", minute: "2-digit" }).format(new Date(millis))
		: t("liveGame.unavailable");

	useEffect(() => {
		if (openId) ensure(openId);
	}, [openId, ensure]);

	return (
		<div className="@container rounded-xl border border-white/6 bg-white/2 overflow-hidden">
			<div className="flex items-center justify-between gap-2 px-3 py-2 border-b border-white/6">
				<p className="text-[10px] font-semibold uppercase tracking-widest text-gray-500">{t("liveGame.recentHistory")}</p>
				{sorted.length > 0 && <span className="text-[10px] text-gray-600">{t("liveGame.historyOpenHint")}</span>}
			</div>
			{rows.length === 0 ? <p className="px-3 py-5 text-center text-xs text-gray-600">{t("liveGame.noHistory")}</p> : rows.map((match) => {
				const map = mapName(match.mapId, assets.maps) || t("liveGame.unavailable");
				const thumb = mapIcon(match.mapId, assets.maps);
				const agent = assets.agents.get(match.agentId.toLowerCase());
				const agentName = agent ? localize(agent.name) : t("liveGame.unavailable");
				const open = Boolean(match.matchId) && openId === match.matchId;
				return (
					<div key={match.matchId || `${match.startMillis}-${match.agentId}`} data-history-row="" className="border-b border-white/5 last:border-0">
						<button
							type="button"
							disabled={!match.matchId}
							aria-expanded={open}
							aria-label={t(open ? "liveGame.historyCloseMatch" : "liveGame.historyOpenMatch", { map })}
							onClick={() => setOpenId(open ? null : match.matchId)}
							className={`group relative w-full min-h-12 grid grid-cols-[46px_minmax(90px,1fr)_auto_20px] @md:grid-cols-[52px_minmax(110px,1fr)_56px_auto_20px] @xl:grid-cols-[52px_minmax(120px,1fr)_56px_120px_auto_20px] @3xl:grid-cols-[52px_minmax(120px,1fr)_56px_120px_96px_64px_64px_112px_20px] items-center gap-2 px-3 py-2 text-left transition-colors hover:bg-white/4 disabled:cursor-default disabled:hover:bg-transparent ${open ? "bg-white/4" : ""}`}
						>
							<span aria-hidden="true" className={`absolute left-0 top-2 bottom-2 w-0.5 rounded-full ${match.won ? "bg-emerald-400/70" : "bg-red-400/70"}`} />
							<span className={`text-[10px] font-bold uppercase tracking-wider ${match.won ? "text-emerald-300" : "text-red-300"}`}>{t(match.won ? "liveGame.win" : "liveGame.loss")}</span>
							<div className="flex items-center gap-2 min-w-0">
								{thumb ? <img src={thumb} alt="" className="hidden @md:block w-12 h-7 rounded object-cover shrink-0" /> : <span className="hidden @md:block w-12 h-7 rounded bg-white/5 shrink-0" />}
								<span className="text-xs font-semibold text-white truncate" title={map}>{map}</span>
							</div>
							<span className="hidden @md:block text-xs tabular-nums text-gray-400">{match.allyRounds} - {match.enemyRounds}</span>
							<div className="hidden @xl:flex items-center gap-1.5 min-w-0">{agent?.icon && <img src={agent.icon} alt="" className="w-6 h-6 rounded shrink-0" />}<span className="text-[10px] text-gray-500 truncate">{agentName}</span></div>
							<span className="text-xs tabular-nums text-gray-200 whitespace-nowrap">{match.kills} / {match.deaths} / {match.assists}</span>
							<span className="hidden @3xl:block text-xs tabular-nums text-gray-400">{t("liveGame.acs")} {match.acs.toFixed(0)}</span>
							<span className="hidden @3xl:block text-xs tabular-nums text-gray-400">{t("liveGame.dpr")} {(match.dpr ?? 0).toFixed(0)}</span>
							<span className="hidden @3xl:block text-[10px] text-gray-600 text-right">{formatDate(match.startMillis)}</span>
							<LuChevronDown aria-hidden="true" className={`justify-self-end size-4 text-gray-500 transition-transform group-hover:text-gray-300 group-disabled:opacity-0 ${open ? "rotate-180" : ""}`} />
						</button>
						{open && (
							<div data-history-details="" className="border-t border-white/5 bg-black/15 px-2 py-3">
								<HistoryMatchDetails
									details={details[match.matchId]}
									error={errors[match.matchId]}
									puuid={puuid}
									onRetry={() => ensure(match.matchId)}
								/>
							</div>
						)}
					</div>
				);
			})}
			{sorted.length > COLLAPSED_ROWS && (
				<button
					type="button"
					onClick={() => setShowAll((value) => !value)}
					className="w-full border-t border-white/6 px-3 py-2 text-[11px] font-semibold text-gray-400 transition-colors hover:bg-white/4 hover:text-gray-200"
				>
					{showAll ? t("liveGame.historyShowFewer") : t("liveGame.historyShowAll", { count: sorted.length })}
				</button>
			)}
		</div>
	);
};

const HistoryMatchDetails = ({
	details,
	error,
	puuid,
	onRetry,
}: {
	details: Parameters<typeof MatchScoreboard>[0]["details"];
	error?: string;
	puuid?: string;
	onRetry: () => void;
}) => {
	const { t } = useTranslation();
	const loaded = useMemo(() => (details ? [details] : []), [details]);
	const assets = useMatchAssets(loaded);
	return (
		<div className="flex flex-col gap-2">
			<MatchScoreboard
				details={details}
				assets={assets}
				loading={!details && !error}
				error={error}
				highlightPuuid={puuid}
				onPlayerSelect={openPlayerPage}
			/>
			{error && (
				<Button size="sm" variant="outline" className="self-start" onClick={onRetry}>
					<LuRotateCw aria-hidden="true" />
					{t("liveGame.retry")}
				</Button>
			)}
		</div>
	);
};
