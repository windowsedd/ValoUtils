import type { LiveGameResponse } from "@/types/live-game";

type Snapshot = Extract<LiveGameResponse, { success: true }>;

/** A live match that just ended, kept until its result is shown or dismissed. */
export type EndedMatch = {
	id: string;
	queueId: string;
	mapId: string | null;
	/** The last live score seen; the scoreboard's final score replaces it. */
	score?: { ally: number; enemy: number };
	endedAt: number;
};

export type MatchRr = {
	earned: number;
	before: number | null;
	after: number | null;
	tierBefore: number | null;
	tierAfter: number | null;
	performanceBonus: number | null;
	afkPenalty: number | null;
	derankProtected: boolean;
};

export type MatchResult = {
	result: "win" | "loss" | "draw" | null;
	score: { ally: number; enemy: number } | null;
	rr: MatchRr | null;
};

export type MatchResultReply =
	| ({ success: true; matchId: string } & MatchResult)
	| { success: false; code?: string; error?: string };

/** Riot posts RR and the scoreboard within seconds to a couple of minutes. */
export const RESULT_POLL_MS = 15_000;
export const RESULT_GIVE_UP_MS = 5 * 60_000;

export const isCompetitive = (queueId: string | null | undefined) => (queueId ?? "").toLowerCase() === "competitive";

/** The match `previous` showed, when `next` says it is over (back in a lobby or the menus). */
export const endedMatchFrom = (previous: Snapshot | null, next: Snapshot, now = Date.now()): EndedMatch | null => {
	const match = previous?.state === "coregame" ? previous.match : null;
	if (!match?.id || (next.state !== "party" && next.state !== "idle")) return null;
	return { id: match.id, queueId: match.queueId ?? "", mapId: match.mapId ?? null, score: match.score, endedAt: now };
};

/** Whether a new snapshot is a different match, so the last one's card goes. */
export const startsAnotherMatch = (ended: EndedMatch, next: Snapshot) =>
	(next.state === "pregame" || next.state === "coregame") && Boolean(next.match?.id) && next.match?.id !== ended.id;

/** Keeps what earlier replies found: a later one never loses the RR or the result. */
export const mergeResult = (current: MatchResult | null, reply: MatchResult): MatchResult => ({
	result: reply.result ?? current?.result ?? null,
	score: reply.score ?? current?.score ?? null,
	rr: reply.rr ?? current?.rr ?? null,
});

/** Everything this match will have: the result, and the RR in Competitive. */
export const resultComplete = (queueId: string, result: MatchResult | null) =>
	Boolean(result?.result) && (!isCompetitive(queueId) || result?.rr != null);

/** "+21", "−15" (a true minus sign) or "0". */
export const signedRr = (rr: number) => (rr > 0 ? `+${rr}` : rr < 0 ? `\u2212${-rr}` : "0");
