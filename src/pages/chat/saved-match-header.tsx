import { useEffect, useId, useRef, useState, type KeyboardEvent, type ReactNode } from "react";
import { LayoutGroup, motion, useReducedMotion } from "framer-motion";
import { LuCheck, LuLink, LuTrash2 } from "react-icons/lu";
import type { SavedMatchDetails } from "@/types/chat";
import { MOTION, nextTabIndex, resolveTransition } from "@/util/motion";
import { useAgentAssets } from "@/util/use-agent-assets";
import { localize, type MapAsset } from "@/util/valorant-assets";
import { queueLabel } from "@/util/valorant-queues";
import { matchOutcome, type MatchOutcome } from "./saved-match-history";

export type SavedMatchTab = "team" | "all" | "scoreboard";

export type SavedMatchHeaderLabels = {
	savedChat: string;
	detailsPending: string;
	unknownMap: string;
	result: Record<MatchOutcome | "pending", string>;
	youPlayed: (agent: string) => string;
	spoke: (count: number) => string;
	copyLink: string;
	copied: string;
	remove: string;
};

const RESULT_COLOR: Record<MatchOutcome | "pending", string> = {
	win: "text-(--signal-pos)",
	loss: "text-(--signal-neg)",
	draw: "text-(--text-secondary)",
	pending: "text-(--text-muted)",
};

const actionClass =
	"flex h-7 items-center gap-1.5 rounded-[6px] border border-white/10 bg-black/35 px-2.5 text-[11px] font-medium text-white/90 outline-none backdrop-blur-sm transition-colors hover:bg-black/55 focus-visible:shadow-[0_0_0_2px_var(--accent-soft)]";

/**
 * The card above a saved match's chat: map art, mode, the agent you played,
 * when it started, the result and score, who spoke, and Copy link / Remove.
 * Replaces the one grey subtitle line the thread header used to carry.
 */
export const SavedMatchHeader = ({
	details,
	map,
	started,
	speakers,
	labels,
	onCopyLink,
	onRemove,
}: {
	details: SavedMatchDetails | null | undefined;
	map: MapAsset | null;
	/** Start time (or last line) already formatted for the viewer. */
	started: string;
	/** Players who wrote saved lines: Riot ID (may be empty) and agent. */
	speakers: { name: string; agentId: string }[];
	labels: SavedMatchHeaderLabels;
	onCopyLink: () => void;
	onRemove: () => void;
}) => {
	const agents = useAgentAssets([details?.agentId, ...speakers.map((speaker) => speaker.agentId)]);
	const [copied, setCopied] = useState(false);
	useEffect(() => {
		if (!copied) return;
		const timer = setTimeout(() => setCopied(false), 1500);
		return () => clearTimeout(timer);
	}, [copied]);

	const outcome = matchOutcome(details) ?? "pending";
	const mine = details?.agentId ? agents.get(details.agentId) : undefined;
	const mapName = map ? localize(map.name) : "";
	const mode = details ? queueLabel(details.queueId) : "";
	const named = speakers.filter((speaker) => speaker.name);
	const spokeText = named.length
		? `${named.slice(0, 2).map((speaker) => speaker.name).join(", ")}${speakers.length > 2 ? ` +${speakers.length - 2}` : ""}`
		: labels.spoke(speakers.length);

	return (
		<section
			data-saved-match-header=""
			className="relative shrink-0 overflow-hidden rounded-[10px] border border-(--border) bg-(--control)"
		>
			{map?.splash && (
				<img src={map.splash} alt="" aria-hidden="true" className="absolute inset-0 size-full object-cover" />
			)}
			{/* Darkens the art behind the text so it reads on any map. */}
			<div aria-hidden="true" className="absolute inset-0 bg-[linear-gradient(105deg,rgba(12,12,14,0.94)_35%,rgba(12,12,14,0.45))]" />
			<div className="relative flex items-end justify-between gap-4 px-4 pb-3 pt-3.5">
				<div className="min-w-0">
					<p className="truncate text-[10px] font-semibold uppercase tracking-[0.08em] text-white/60">
						{[mode || labels.detailsPending, labels.savedChat].join(" · ")}
					</p>
					<h2 className="mt-0.5 truncate text-[22px] font-extrabold uppercase leading-tight tracking-[0.06em] text-white">
						{mapName || (details ? labels.unknownMap : labels.detailsPending)}
					</h2>
					<p className="mt-1 flex min-w-0 items-center gap-1.5 text-[11px] text-white/75">
						{mine?.icon && <img src={mine.icon} alt="" className="size-4.5 shrink-0 rounded-[4px]" />}
						{mine && <span className="truncate">{labels.youPlayed(localize(mine.name))}</span>}
						{mine && <span aria-hidden="true">·</span>}
						<span className="shrink-0">{started}</span>
					</p>
				</div>
				<div data-outcome={outcome} className={`shrink-0 text-right ${RESULT_COLOR[outcome]}`}>
					<p className="text-[10px] font-bold uppercase tracking-[0.14em]">{labels.result[outcome]}</p>
					<p className="text-[28px] font-extrabold leading-none [font-variant-numeric:tabular-nums]">
						{details && details.won !== null ? `${details.roundsWon}–${details.roundsLost}` : "—"}
					</p>
				</div>
			</div>
			<div className="relative flex items-center justify-between gap-3 border-t border-white/10 bg-black/30 px-4 py-1.5">
				<div className="flex min-w-0 items-center gap-2 text-[11px] text-white/70">
					{speakers.length > 0 && (
						<span className="flex shrink-0">
							{speakers.slice(0, 5).map((speaker, index) => {
								const icon = speaker.agentId ? agents.get(speaker.agentId)?.icon : null;
								return icon ? (
									<img
										key={`${speaker.agentId}:${index}`}
										src={icon}
										alt=""
										className={`size-5 rounded-full border border-black/60 bg-(--control) ${index ? "-ml-1.5" : ""}`}
									/>
								) : (
									<span
										key={`none:${index}`}
										className={`size-5 rounded-full border border-black/60 bg-(--control) ${index ? "-ml-1.5" : ""}`}
									/>
								);
							})}
						</span>
					)}
					<span data-speaker-names="" className="truncate">{speakers.length > 0 ? spokeText : ""}</span>
				</div>
				<div data-export-skip="" className="flex shrink-0 items-center gap-1.5">
					<button
						type="button"
						onClick={() => {
							onCopyLink();
							setCopied(true);
						}}
						className={actionClass}
					>
						{copied ? <LuCheck className="size-3.5 text-(--signal-pos)" /> : <LuLink className="size-3.5" />}
						{copied ? labels.copied : labels.copyLink}
					</button>
					<button
						type="button"
						data-remove-saved-match=""
						onClick={onRemove}
						className={`${actionClass} hover:text-(--signal-neg)`}
						aria-label={labels.remove}
						title={labels.remove}
					>
						<LuTrash2 className="size-3.5" />
					</button>
				</div>
			</div>
		</section>
	);
};

/** Team chat · All chat · Scoreboard, under the saved match's header. */
export const SavedMatchTabs = ({
	value,
	onChange,
	counts,
	labels,
	actions,
}: {
	value: SavedMatchTab;
	onChange: (tab: SavedMatchTab) => void;
	counts: { team: number; all: number };
	labels: Record<SavedMatchTab, string>;
	/** Buttons at the right of the tabs. */
	actions?: ReactNode;
}) => {
	const tabs: SavedMatchTab[] = ["team", "all", "scoreboard"];
	const groupId = useId();
	const reducedMotion = useReducedMotion();
	const [instant, setInstant] = useState(false);
	const tabRefs = useRef<(HTMLButtonElement | null)[]>([]);
	const indicatorTransition = resolveTransition(MOTION.tabIndicator, {
		reducedMotion,
		instant,
	});

	const handleKeyDown = (index: number) => (event: KeyboardEvent<HTMLButtonElement>) => {
		const next = nextTabIndex(index, tabs.length, event.key, "horizontal");
		if (next === null) return;
		event.preventDefault();
		const target = tabs[next];
		if (!target) return;
		setInstant(true);
		onChange(target);
		tabRefs.current[next]?.focus();
	};

	return (
		<LayoutGroup id={groupId}>
			<div className="@container shrink-0">
			{/* With large text the buttons move to a second line instead of off the edge. */}
			<div className="flex flex-wrap items-center justify-between gap-x-3 border-b border-(--line) px-1">
			<div role="tablist" aria-label={labels.scoreboard} className="flex gap-3 @xl:gap-5">
				{tabs.map((tab, index) => {
					const active = value === tab;
					const count = tab === "scoreboard" ? null : counts[tab];
					return (
						<button
							key={tab}
							ref={(element) => {
								tabRefs.current[index] = element;
							}}
							type="button"
							role="tab"
							aria-selected={active}
							tabIndex={active ? 0 : -1}
							data-saved-tab={tab}
							onClick={() => {
								setInstant(false);
								onChange(tab);
							}}
							onKeyDown={handleKeyDown(index)}
							className={`page-tab press-flat relative flex h-9 items-center gap-1.5 whitespace-nowrap text-[12px] font-medium outline-none transition-colors duration-150 focus-visible:text-(--text-primary) ${
								active
									? "text-(--text-primary)"
									: "text-(--text-muted) hover:text-(--text-secondary)"
							}`}
						>
							{labels[tab]}
							{count !== null && (
								<span className="hidden text-[10px] text-(--text-muted) [font-variant-numeric:tabular-nums] @md:inline">
									{count}
								</span>
							)}
							{active && (
								<motion.span
									layoutId={`${groupId}-indicator`}
									aria-hidden="true"
									data-tab-indicator=""
									transition={indicatorTransition}
									className="pointer-events-none absolute inset-x-0 bottom-[-1px] h-0.5 rounded-full bg-(--accent)"
								/>
							)}
						</button>
					);
				})}
			</div>
			{actions}
			</div>
			</div>
		</LayoutGroup>
	);
};
