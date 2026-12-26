import { useEffect } from "react";
import { useTranslation } from "react-i18next";
import type { MatchDetailsLoader } from "@/components/match-scoreboard";
import { SectionCard } from "@/components/section-card";
import type { FriendMatch } from "@/types/friend-profile";
import { dateLocale } from "@/util/date-locale";
import { queueLabel } from "@/util/valorant-queues";
import { DAY_STARTS_AT, type Outcome, summarizeToday } from "./career-today";

const POS = "text-(--signal-pos)";
const NEG = "text-(--signal-neg)";
const signColor = (value: number | null) => (!value ? "text-(--text-primary)" : value > 0 ? POS : NEG);
const signed = (value: number) => `${value > 0 ? "+" : ""}${value}`;

const BAR: Record<Exclude<Outcome, null>, string> = {
	win: "bg-(--signal-pos)",
	loss: "bg-(--signal-neg)",
	draw: "bg-(--text-muted)",
	none: "bg-(--text-muted)",
};

/** Wins, losses, RR and K/D since this morning, over the matches the page has loaded anyway. */
export const TodayCard = ({ puuid, matches, loader, now = Date.now() }: {
	puuid: string;
	matches: FriendMatch[];
	loader: MatchDetailsLoader;
	now?: number;
}) => {
	const { t } = useTranslation();
	const { details, errors, prefetch } = loader;
	const today = summarizeToday(matches, details, puuid, now);
	const older = today.matches.slice(0, -15).map(({ match }) => match.matchId).join(" ");
	// The history below fetches the newest 15 itself; only a longer day needs more.
	useEffect(() => {
		if (older) prefetch(older.split(" "));
	}, [prefetch, older]);

	const waiting = today.matches.filter(({ match, outcome }) => outcome === null && !errors[match.matchId]).length;
	const failed = today.matches.filter(({ match, outcome }) => outcome === null && errors[match.matchId]).length;
	const decided = today.wins + today.losses + today.draws;
	const outcomeLabel = (outcome: Outcome) =>
		outcome === "win" ? t("matches.victory") : outcome === "loss" ? t("matches.defeat") : outcome === "draw" ? t("liveGame.draw") : "";
	const time = (millis: number) => new Date(millis).toLocaleTimeString(dateLocale(), { hour: "2-digit", minute: "2-digit" });

	const figures = [
		{
			label: t("career.todayRecord"),
			value: (
				<>
					<span className={today.wins ? POS : ""}>{today.wins}</span>
					<span className="text-(--text-muted)"> – </span>
					<span className={today.losses ? NEG : ""}>{today.losses}</span>
					{today.draws > 0 && <span className="text-(--text-muted)"> – {today.draws}</span>}
				</>
			),
		},
		{ label: t("liveGame.winRate"), value: decided ? `${Math.round((today.wins / decided) * 100)}%` : "—" },
		{ label: "RR", value: today.rr === null ? "—" : <span className={signColor(today.rr)}>{signed(today.rr)}</span> },
		{ label: t("liveGame.kd"), value: today.kd === null ? "—" : today.kd.toFixed(2) },
	];

	return (
		<SectionCard
			title={t("career.today")}
			right={
				<span>
					{today.matches.length > 0 && `${t("career.todayMatches", { count: today.matches.length })}${today.more ? "+" : ""} · `}
					{t("career.todaySince", { time: time(new Date(now).setHours(DAY_STARTS_AT, 0, 0, 0)) })}
				</span>
			}
		>
			{today.matches.length === 0 ? (
				<p className="px-3 py-2 text-[12px] text-(--text-muted)">{t("career.todayNone")}</p>
			) : (
				<div data-career-today="" className="px-3 py-2">
					<dl className="grid grid-cols-2 gap-3 sm:grid-cols-4">
						{figures.map(({ label, value }) => (
							<div key={label}>
								<dt className="text-[10px] font-medium text-(--text-muted)">{label}</dt>
								{/* `.tabular-nums` sets its own size from its parent's. */}
								<dd className="mt-0.5 text-[20px] leading-tight font-semibold text-(--text-primary)">
									<span className="tabular-nums">{value}</span>
								</dd>
							</div>
						))}
					</dl>
					{/* One bar per match, first to latest. */}
					<ol className="mt-3 flex gap-1">
						{today.matches.map(({ match, outcome }) => {
							const label = [
								time(match.startMillis),
								queueLabel(match.queueId),
								outcomeLabel(outcome),
								match.rrEarned === null ? "" : `${signed(match.rrEarned)} RR`,
							].filter(Boolean).join(" · ");
							return (
								<li key={match.matchId} title={label} className="max-w-12 min-w-0 flex-1 py-1">
									<span className={`block h-1.5 rounded-full ${outcome ? BAR[outcome] : "bg-(--control)"}`} />
									<span className="sr-only">{label}</span>
								</li>
							);
						})}
					</ol>
					{(waiting > 0 || failed > 0) && (
						<p className="mt-1.5 text-[11px] text-(--text-muted)">
							{waiting > 0 ? t("career.todayLoading", { count: waiting }) : t("career.todayMissing", { count: failed })}
						</p>
					)}
				</div>
			)}
		</SectionCard>
	);
};
