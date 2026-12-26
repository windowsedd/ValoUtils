import { dateLocale } from "@/util/date-locale";
import { Fragment, useEffect, useMemo, useState } from "react";
import { LuCheck, LuHistory, LuMessageSquare, LuSearch, LuTrash2 } from "react-icons/lu";
import type { SavedChatMatch } from "@/types/chat";
import { useAgentAssets } from "@/util/use-agent-assets";
import { getMaps, localize, type MapAsset } from "@/util/valorant-assets";
import { queueLabel } from "@/util/valorant-queues";
import { matchOutcome, relativeDay, savedMatchList, savedSenderName, type MatchOutcome, type SavedMatchSummary } from "./saved-match-history";

export type SavedMatchPickerLabels = {
	title: string;
	current: string;
	currentHint: string;
	empty: string;
	search: string;
	noResults: string;
	today: string;
	yesterday: string;
	counts: (team: number, all: number) => string;
	speakers: (count: number) => string;
	noMessages: string;
	outcome: Record<MatchOutcome, string>;
	/** A speaker whose Riot ID and agent are both unknown. */
	unknownSpeaker?: string;
	/** Card heading while map and mode haven't been looked up. */
	detailsPending?: string;
	/** Remove labels; only used with `onRemove`. */
	remove?: string;
	select?: string;
	cancel?: string;
	selectAll?: string;
	removeSelected?: (count: number) => string;
};

const OUTCOME_TEXT: Record<MatchOutcome, string> = {
	win: "text-(--signal-pos)",
	loss: "text-(--signal-neg)",
	draw: "text-(--text-secondary)",
};

/** The card's left edge: green win, red loss, grey draw or not known yet. */
const OUTCOME_EDGE: Record<MatchOutcome | "unknown", string> = {
	win: "bg-(--signal-pos)",
	loss: "bg-(--signal-neg)",
	draw: "bg-(--text-muted)",
	unknown: "bg-(--border)",
};

/** Riot's mapId is the asset path; getMaps keys both it and its last segment. */
const mapFor = (maps: Map<string, MapAsset>, mapId: string) => {
	const key = mapId.toLowerCase();
	return maps.get(key) ?? maps.get(key.split("/").filter(Boolean).pop() ?? "") ?? null;
};

const rowClass = (selected: boolean) =>
	`flex w-full flex-col gap-0.5 rounded-[8px] border px-2.5 py-2 text-left outline-none transition-colors duration-150 focus-visible:shadow-[0_0_0_2px_var(--accent-soft)] ${
		selected
			? "border-(--accent-border) bg-[rgba(128,100,233,0.15)]"
			: "border-transparent hover:bg-(--surface-hover)"
	}`;

const cardClass = (selected: boolean) =>
	`relative grid w-full shrink-0 grid-cols-[3px_44px_minmax(0,1fr)] overflow-hidden rounded-[9px] border text-left outline-none transition-colors duration-150 focus-visible:shadow-[0_0_0_2px_var(--accent-soft)] ${
		selected
			? "border-(--accent-border) bg-[rgba(128,100,233,0.13)]"
			: "border-transparent bg-(--control)/45 hover:border-(--border) hover:bg-(--surface-hover)"
	}`;

/** "Today", "Yesterday" or a short date: the list's group headings. */
const dayLabel = (at: number, now: number, labels: SavedMatchPickerLabels) => {
	const day = relativeDay(at, now);
	return day === "today"
		? labels.today
		: day === "yesterday"
			? labels.yesterday
			: new Date(at).toLocaleDateString(dateLocale(), { month: "short", day: "numeric", weekday: "short" });
};

const clock = (at: number) => new Date(at).toLocaleTimeString(dateLocale(), { hour: "2-digit", minute: "2-digit" });

export const SavedMatchPicker = ({
	matches,
	channel,
	selected,
	onSelect,
	labels,
	showCurrent = true,
	fill = false,
	names,
	onRemove,
}: {
	matches: readonly SavedChatMatch[];
	channel: "team" | "all";
	selected: string | null;
	onSelect: (matchUuid: string | null) => void;
	labels: SavedMatchPickerLabels;
	/** Offer a "Current chat" row that returns to the live room. */
	showCurrent?: boolean;
	/** Grow to the panel's height instead of a short scrolling list. */
	fill?: boolean;
	/** Riot IDs by lowercase PUUID, for speakers match details don't name. */
	names?: Readonly<Record<string, string>>;
	/** Shows a Remove button on each card (bottom right) and a Select mode with checkboxes. */
	onRemove?: (matchUuids: string[]) => void;
}) => {
	const [query, setQuery] = useState("");
	const list = useMemo(() => savedMatchList(matches, channel, query), [matches, channel, query]);
	// Select mode: cards become checkboxes, removed together from the bar below.
	const [picking, setPicking] = useState(false);
	const [checked, setChecked] = useState<ReadonlySet<string>>(new Set());
	// Only matches still listed count (removed ones drop out of `matches`).
	const checkedNow = matches.filter((match) => checked.has(match.matchUuid)).map((match) => match.matchUuid);
	const allChecked = list.length > 0 && list.every((summary) => checked.has(summary.matchUuid));
	const toggle = (matchUuid: string) =>
		setChecked((current) => {
			const next = new Set(current);
			if (!next.delete(matchUuid)) next.add(matchUuid);
			return next;
		});
	const stopPicking = () => {
		setPicking(false);
		setChecked(new Set());
	};
	if (picking && matches.length === 0) stopPicking();
	const now = Date.now();
	const [maps, setMaps] = useState<Map<string, MapAsset>>(new Map());
	const hasDetails = matches.some((match) => match.details);
	useEffect(() => {
		if (!hasDetails) return;
		let cancelled = false;
		getMaps()
			.then((loaded) => {
				if (!cancelled) setMaps(loaded);
			})
			.catch(() => {});
		return () => {
			cancelled = true;
		};
	}, [hasDetails]);
	// Your agent per match, and speakers' agents for the last line's name.
	const agents = useAgentAssets(
		matches.flatMap((match) => [
			match.details?.agentId,
			...(match.details?.speakers ?? []).map((speaker) => speaker.agentId),
			...(match.speakers ?? []).map((speaker) => speaker.agentId),
		]),
	);
	/** Riot ID, else the speaker's agent, else "Unknown" — never a bare "?". */
	const speakerName = (summary: SavedMatchSummary) => {
		if (!summary.last) return "";
		const named = savedSenderName(summary.last, summary.roster, names);
		if (named) return named;
		const id = summary.last.sender.split("@")[0]!.toLowerCase();
		const agentId = summary.roster.find((speaker) => speaker.puuid === id)?.agentId;
		const agentName = agentId ? localize(agents.get(agentId)?.name) : "";
		return agentName || labels.unknownSpeaker || "?";
	};

	return (
		<section data-saved-match-picker="" aria-label={labels.title} className={`flex flex-col px-2 pb-1 pt-2 ${fill ? "min-h-0 flex-1" : ""}`}>
			<h3 className="flex items-center justify-between px-2 pb-1.5 text-[11px] font-medium text-(--text-muted)">
				<span>{labels.title}</span>
				<span className="flex items-center gap-2">
					<span className="[font-variant-numeric:tabular-nums]">{matches.length || ""}</span>
					{onRemove && matches.length > 0 && (
						<button
							type="button"
							data-saved-match-select=""
							aria-pressed={picking}
							onClick={() => (picking ? stopPicking() : setPicking(true))}
							className="rounded-[4px] px-1 py-0.5 text-[10px] font-semibold normal-case tracking-normal text-(--text-secondary) outline-none transition-colors hover:bg-(--surface-hover) hover:text-(--text-primary) focus-visible:shadow-[0_0_0_2px_var(--accent-soft)]"
						>
							{picking ? labels.cancel : labels.select}
						</button>
					)}
				</span>
			</h3>

			{showCurrent && (
				<button type="button" aria-current={selected === null || undefined} onClick={() => onSelect(null)} className={rowClass(selected === null)}>
					<span className="flex items-center gap-1.5 text-[12px] font-medium text-(--text-primary)">
						<LuMessageSquare className="size-3.5 shrink-0 text-(--signal-pos)" />
						{labels.current}
					</span>
					<span className="truncate text-[11px] text-(--text-muted)">{labels.currentHint}</span>
				</button>
			)}

			{matches.length === 0 ? (
				<p className="px-2 pt-2 text-[11px] leading-5 text-(--text-muted)">{labels.empty}</p>
			) : (
				<>
					{matches.length > 3 && (
						<label className="mx-0.5 mt-2 flex h-7 items-center gap-1.5 rounded-[6px] border border-(--border) bg-(--control) px-2 focus-within:border-(--accent)">
							<LuSearch className="size-3 shrink-0 text-(--text-muted)" />
							<input
								type="search"
								value={query}
								onChange={(event) => setQuery(event.target.value)}
								placeholder={labels.search}
								aria-label={labels.search}
								className="min-w-0 flex-1 bg-transparent text-[11px] text-(--text-primary) outline-none placeholder:text-(--text-muted)"
							/>
						</label>
					)}
					<div className={`mt-1.5 flex flex-col gap-1 overflow-y-auto pb-1 ${fill ? "min-h-0 flex-1" : "max-h-60"}`}>
						{list.length === 0 && <p className="px-2 py-2 text-[11px] text-(--text-muted)">{labels.noResults}</p>}
						{list.map((summary, index) => {
							const isSelected = selected === summary.matchUuid;
							const details = summary.details;
							const map = details ? mapFor(maps, details.mapId) : null;
							const agent = details?.agentId ? agents.get(details.agentId) : undefined;
							const outcome = matchOutcome(details);
							const mapName = map ? localize(map.name) : "";
							const mode = details ? queueLabel(details.queueId) : "";
							const heading = [mapName, mode].filter(Boolean).join(" · ");
							const art = map?.listViewIcon;
							const isChecked = checked.has(summary.matchUuid);
							const day = dayLabel(summary.at, now, labels);
							const newDay = index === 0 || dayLabel(list[index - 1]!.at, now, labels) !== day;
							return (
								<Fragment key={summary.matchUuid}>
								{newDay && (
									<p data-saved-day="" className="px-1.5 pb-0.5 pt-2 text-[10px] font-semibold text-(--text-muted) first:pt-0.5">
										{day}
									</p>
								)}
								{/* The card and its Remove button are siblings: a button can't hold a button. */}
								<div className="group relative shrink-0">
								<button
									type="button"
									data-saved-match={summary.matchUuid}
									aria-current={(!picking && isSelected) || undefined}
									role={picking ? "checkbox" : undefined}
									aria-checked={picking ? isChecked : undefined}
									onClick={() => (picking ? toggle(summary.matchUuid) : onSelect(summary.matchUuid))}
									title={summary.matchUuid}
									className={cardClass(picking ? isChecked : isSelected)}
								>
									<span aria-hidden="true" className={OUTCOME_EDGE[outcome ?? "unknown"]} />
									{/* Map art with your agent in its corner. */}
									<span aria-hidden="true" className="relative min-h-14 bg-(--control)">
										{art ? (
											<img src={art} alt="" className="absolute inset-0 size-full object-cover opacity-80" />
										) : (
											<LuHistory className="absolute left-1/2 top-1/2 size-3.5 -translate-x-1/2 -translate-y-1/2 text-(--text-muted)" />
										)}
										{agent?.icon && (
											<img
												src={agent.icon}
												alt=""
												className="absolute bottom-1 right-1 size-5 rounded-[5px] border border-black/50 bg-(--control) object-cover"
											/>
										)}
										{picking && (
											<span
												className={`absolute left-1 top-1 grid size-4 place-items-center rounded-[4px] border ${
													isChecked ? "border-(--accent) bg-(--accent) text-white" : "border-(--border) bg-(--control)"
												}`}
											>
												{isChecked && <LuCheck className="size-3" />}
											</span>
										)}
									</span>
									<span className="flex min-w-0 flex-col gap-0.5 px-2.5 py-2">
										<span className="flex items-center justify-between gap-2">
											<span className={`truncate text-[12px] font-medium ${heading ? "text-(--text-primary)" : "text-(--text-secondary)"}`}>
												{heading || labels.detailsPending || clock(summary.at)}
											</span>
											{outcome && details && (
												<span
													data-outcome={outcome}
													className={`shrink-0 text-[11px] font-bold [font-variant-numeric:tabular-nums] ${OUTCOME_TEXT[outcome]}`}
												>
													{labels.outcome[outcome]} {details.roundsWon}–{details.roundsLost}
												</span>
											)}
										</span>
										<span className="truncate text-[10px] text-(--text-muted) [font-variant-numeric:tabular-nums]">
											{clock(summary.at)} · {labels.counts(summary.team, summary.all)}
										</span>
										<span className={`truncate text-[11px] text-(--text-secondary) ${onRemove && !picking ? "pr-6" : ""}`}>
											{summary.last ? (
												<>
													<span className="text-(--text-muted)">{speakerName(summary)}: </span>
													{summary.last.body}
												</>
											) : (
												labels.noMessages
											)}
										</span>
									</span>
								</button>
								{onRemove && !picking && (
									<button
										type="button"
										data-remove-saved-match={summary.matchUuid}
										aria-label={labels.remove}
										title={labels.remove}
										onClick={() => onRemove([summary.matchUuid])}
										className="absolute bottom-1.5 right-1.5 grid size-6 place-items-center rounded-[6px] text-(--text-muted) opacity-40 outline-none transition-[opacity,color,background-color] duration-150 hover:bg-(--surface-hover) hover:text-(--signal-neg) hover:opacity-100 focus-visible:opacity-100 focus-visible:shadow-[0_0_0_2px_var(--accent-soft)] group-hover:opacity-100"
									>
										<LuTrash2 className="size-3.5" />
									</button>
								)}
								</div>
								</Fragment>
							);
						})}
					</div>
					{picking && onRemove && (
						<div className="mt-1.5 flex items-center gap-2 border-t border-(--line) px-1 pt-2">
							<button
								type="button"
								onClick={() => setChecked(allChecked ? new Set() : new Set(list.map((summary) => summary.matchUuid)))}
								className="h-7 rounded-[6px] px-2 text-[11px] font-medium text-(--text-secondary) outline-none transition-colors hover:bg-(--surface-hover) hover:text-(--text-primary) focus-visible:shadow-[0_0_0_2px_var(--accent-soft)]"
							>
								{labels.selectAll}
							</button>
							<button
								type="button"
								data-remove-saved-matches=""
								disabled={checkedNow.length === 0}
								onClick={() => onRemove(checkedNow)}
								className="ml-auto flex h-7 items-center gap-1.5 rounded-[6px] border border-(--signal-neg)/40 px-2.5 text-[11px] font-medium text-(--signal-neg) outline-none transition-colors hover:bg-(--signal-neg)/10 focus-visible:shadow-[0_0_0_2px_var(--accent-soft)] disabled:cursor-not-allowed disabled:opacity-40"
							>
								<LuTrash2 className="size-3.5" aria-hidden="true" />
								{labels.removeSelected?.(checkedNow.length)}
							</button>
						</div>
					)}
				</>
			)}
		</section>
	);
};
