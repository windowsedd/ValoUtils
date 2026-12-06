import type { MatchDetails, MatchListEntry } from "@/types/matches";

export const MATCH_SORTS = ["newest", "oldest", "kd", "kills", "acs", "result"] as const;
export type MatchSort = (typeof MATCH_SORTS)[number];

/** Your line in a match, when its details have loaded. */
const selfOf = (details?: MatchDetails) => details?.players.find((player) => player.isSelf);

/** 1 win, 0 loss, null when unknown or a mode without two teams (Deathmatch). */
const resultOf = (details?: MatchDetails): number | null => {
	const self = selfOf(details);
	const team = self
		? details?.teams.find((candidate) => candidate.teamId === self.teamId && (candidate.teamId === "Red" || candidate.teamId === "Blue"))
		: undefined;
	return team ? Number(team.won) : null;
};

/** The value a stat sort orders by; null sorts last whatever the direction. */
const statOf = (sort: MatchSort, details?: MatchDetails): number | null => {
	const self = selfOf(details);
	if (sort === "result") return resultOf(details);
	if (!self) return null;
	if (sort === "kd") return self.kills / Math.max(1, self.deaths);
	if (sort === "kills") return self.kills;
	if (sort === "acs") return self.acs;
	return null;
};

/**
 * Orders the loaded page of matches. Newest/oldest use the list's own start
 * times; the stat sorts read each match's details, and a match whose details
 * haven't loaded (or have no such stat) goes last, newest first among those,
 * so a sort never hides a row. Ties fall back to newest first.
 */
export const sortMatches = (
	entries: readonly MatchListEntry[],
	details: Readonly<Record<string, MatchDetails | undefined>>,
	sort: MatchSort,
): MatchListEntry[] => {
	const newestFirst = (a: MatchListEntry, b: MatchListEntry) => b.startMillis - a.startMillis;
	if (sort === "newest") return [...entries].sort(newestFirst);
	if (sort === "oldest") return [...entries].sort((a, b) => a.startMillis - b.startMillis);
	return [...entries].sort((a, b) => {
		const left = statOf(sort, details[a.matchId]);
		const right = statOf(sort, details[b.matchId]);
		if (left === null && right === null) return newestFirst(a, b);
		if (left === null) return 1;
		if (right === null) return -1;
		return right - left || newestFirst(a, b);
	});
};
