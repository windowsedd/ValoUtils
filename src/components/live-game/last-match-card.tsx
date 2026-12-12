import type { LiveGameAssets } from "@/components/live-game/use-live-game-assets";
import { reportIpcError } from "@/util/ipc";
import { mapName, mapSplash } from "@/util/valorant-maps";
import { queueLabel } from "@/util/valorant-queues";
import { tierColor, tierName } from "@/util/valorant-ranks";
import { invoke } from "@tauri-apps/api/core";
import { useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import { LuArrowDown, LuArrowUp, LuLoaderCircle, LuShieldCheck, LuX } from "react-icons/lu";
import {
	RESULT_GIVE_UP_MS,
	RESULT_POLL_MS,
	isCompetitive,
	mergeResult,
	resultComplete,
	signedRr,
	type EndedMatch,
	type MatchResult,
	type MatchResultReply,
} from "./last-match-result";

const POS = "var(--signal-pos)";
const NEG = "var(--signal-neg)";

/**
 * Asks for the ended match's result until Riot has posted it (RR included in
 * Competitive) or {@link RESULT_GIVE_UP_MS} has passed since it ended.
 */
const useMatchResult = (match: EndedMatch) => {
	const [result, setResult] = useState<MatchResult | null>(null);
	const [waiting, setWaiting] = useState(true);
	useEffect(() => {
		let cancelled = false;
		let timer = 0;
		let found: MatchResult | null = null;
		const competitive = isCompetitive(match.queueId);
		setResult(null);
		setWaiting(true);
		const ask = () => {
			invoke<MatchResultReply>("live_match_result", { args: [match.id, competitive] })
				.catch((error): MatchResultReply => ({ success: false, error: String(error) }))
				.then((reply) => {
					if (cancelled) return;
					if (reply.success) {
						found = mergeResult(found, reply);
						setResult(found);
					}
					const loginRequired = !reply.success && reply.code === "loginRequired";
					if (resultComplete(match.queueId, found) || loginRequired || Date.now() - match.endedAt >= RESULT_GIVE_UP_MS) {
						setWaiting(false);
						return;
					}
					timer = window.setTimeout(ask, RESULT_POLL_MS);
				});
		};
		ask();
		return () => {
			cancelled = true;
			window.clearTimeout(timer);
		};
	}, [match.id, match.queueId, match.endedAt]);
	return { result, waiting };
};

type Props = {
	match: EndedMatch;
	assets: LiveGameAssets;
	onDismiss: () => void;
};

/** "Victory 13–9 · +21 RR → Gold 2 · 11 RR" for the match that just ended. */
export const LastMatchCard = ({ match, assets, onDismiss }: Props) => {
	const { t } = useTranslation();
	const { result, waiting } = useMatchResult(match);
	const competitive = isCompetitive(match.queueId);
	const outcome = result?.result ?? null;
	const score = result?.score ?? match.score ?? null;
	const rr = result?.rr ?? null;
	const tone = outcome === "win" ? POS : outcome === "loss" ? NEG : "var(--text-primary)";
	const splash = mapSplash(match.mapId, assets.maps);
	const map = mapName(match.mapId, assets.maps);
	const tierAfter = rr?.tierAfter ?? 0;
	const tierBefore = rr?.tierBefore ?? 0;
	const promoted = tierAfter > 0 && tierBefore > 0 && tierAfter > tierBefore;
	const demoted = tierAfter > 0 && tierBefore > 0 && tierAfter < tierBefore;
	const tierIcon = tierAfter > 0 ? assets.tiers.get(tierAfter)?.icon : undefined;
	const heading = outcome === "win"
		? t("matches.victory")
		: outcome === "loss"
			? t("matches.defeat")
			: outcome === "draw"
				? t("liveGame.draw")
				: t("liveGame.matchOver");

	const dismiss = () => {
		invoke("analytics_track", { args: ["live:last-match-dismiss"] }).catch(reportIpcError);
		onDismiss();
	};

	return (
		<section
			data-last-match=""
			className="relative overflow-hidden rounded-[12px] border border-(--border) bg-(--control)"
			aria-label={t("liveGame.lastMatch")}
		>
			{splash && <img src={splash} alt="" aria-hidden="true" className="absolute inset-0 size-full object-cover" />}
			<div aria-hidden="true" className="absolute inset-0 bg-[linear-gradient(105deg,rgba(12,12,14,0.95)_40%,rgba(12,12,14,0.55))]" />
			<span aria-hidden="true" className="absolute inset-y-0 left-0 w-[3px]" style={{ background: outcome ? tone : "transparent" }} />
			{/* Wraps the RR under the result when the page is narrow. */}
			<div className="relative flex flex-wrap items-center gap-x-4 gap-y-2 py-3 pl-4 pr-12">
				<div className="min-w-48 flex-1">
					<p className="text-[10px] font-semibold uppercase tracking-[0.08em] text-white/65">
						{[t("liveGame.lastMatch"), queueLabel(match.queueId), map].filter(Boolean).join(" · ")}
					</p>
					<h2 className="mt-0.5 flex items-baseline gap-2 text-[22px] font-extrabold uppercase leading-tight tracking-[0.04em]" style={{ color: tone }}>
						{heading}
						{score && (
							<span className="text-[17px] font-bold text-white/85">
								<span className="tabular-nums">{score.ally}–{score.enemy}</span>
							</span>
						)}
					</h2>
					{!outcome && waiting && (
						<p className="mt-1 flex items-center gap-1.5 text-[12px] text-white/65">
							<LuLoaderCircle aria-hidden="true" className="animate-spin motion-reduce:animate-none" />
							{t("liveGame.resultWaiting")}
						</p>
					)}
				</div>

				{competitive && (
					<div className="ml-auto flex shrink-0 flex-col items-end gap-1 text-right" aria-live="polite">
						{rr ? (
							<>
								{/* `.tabular-nums` sets its own em size, so it sits on an inner span. */}
								<p className="text-[26px] font-extrabold leading-none" style={{ color: rr.earned > 0 ? POS : rr.earned < 0 ? NEG : "var(--text-primary)" }}>
									<span className="tabular-nums">{signedRr(rr.earned)}</span> <span className="text-[14px] font-bold">RR</span>
								</p>
								{tierAfter > 0 && (
									<p className="flex items-center gap-1.5 text-[12px]">
										{tierIcon && <img src={tierIcon} alt="" className="h-5 w-5 object-contain" />}
										<span className="font-semibold" style={{ color: tierColor(tierAfter) }}>{tierName(tierAfter)}</span>
										{rr.after != null && <span className="tabular-nums text-white/65">· {rr.after} RR</span>}
									</p>
								)}
								<div className="flex flex-wrap justify-end gap-1.5 text-[10px]">
									{(promoted || demoted) && (
										<span className={`flex items-center gap-1 rounded-full border border-white/15 bg-black/30 px-2 py-0.5 font-semibold ${promoted ? "text-(--signal-pos)" : "text-(--signal-neg)"}`}>
											{promoted ? <LuArrowUp aria-hidden="true" /> : <LuArrowDown aria-hidden="true" />}
											{t(promoted ? "career.promoted" : "career.demoted")}
										</span>
									)}
									{rr.performanceBonus != null && (
										<span className="rounded-full border border-white/15 bg-black/30 px-2 py-0.5 text-white/75">
											{t("liveGame.performanceBonus", { rr: signedRr(rr.performanceBonus) })}
										</span>
									)}
									{rr.afkPenalty != null && (
										<span className="rounded-full border border-white/15 bg-black/30 px-2 py-0.5 text-(--signal-neg)">
											{t("liveGame.afkPenalty", { rr: signedRr(-Math.abs(rr.afkPenalty)) })}
										</span>
									)}
									{rr.derankProtected && (
										<span className="flex items-center gap-1 rounded-full border border-white/15 bg-black/30 px-2 py-0.5 text-white/75">
											<LuShieldCheck aria-hidden="true" />
											{t("liveGame.derankProtected")}
										</span>
									)}
								</div>
							</>
						) : waiting ? (
							<p className="flex items-center gap-1.5 text-[12px] text-white/65">
								<LuLoaderCircle aria-hidden="true" className="animate-spin motion-reduce:animate-none" />
								{t("liveGame.rrWaiting")}
							</p>
						) : (
							<p className="max-w-56 text-[12px] text-white/65">{t("liveGame.rrNotPosted")}</p>
						)}
					</div>
				)}

				<button
					type="button"
					onClick={dismiss}
					aria-label={t("liveGame.dismissLastMatch")}
					className="absolute right-1.5 top-1.5 grid size-9 place-items-center rounded-lg text-white/60 transition-colors hover:bg-white/10 hover:text-white focus-visible:outline-none focus-visible:shadow-[0_0_0_2px_var(--accent-soft)] motion-reduce:transition-none"
				>
					<LuX aria-hidden="true" />
				</button>
			</div>
		</section>
	);
};
