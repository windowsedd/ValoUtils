import { describe, expect, test } from "bun:test";
import type { MatchDetails, MatchListEntry } from "@/types/matches";
import { sortMatches } from "./match-sort";

const entry = (matchId: string, startMillis: number): MatchListEntry => ({ matchId, startMillis, queueId: "competitive" });

const details = (matchId: string, kills: number, deaths: number, acs: number, won: boolean | null): MatchDetails =>
	({
		matchId,
		teams:
			won === null
				? [{ teamId: "me", won: true, roundsWon: 0, roundsPlayed: 0 }]
				: [
						{ teamId: "Blue", won, roundsWon: 13, roundsPlayed: 20 },
						{ teamId: "Red", won: !won, roundsWon: 7, roundsPlayed: 20 },
					],
		players: [{ isSelf: true, teamId: won === null ? "me" : "Blue", kills, deaths, acs }],
	}) as unknown as MatchDetails;

const entries = [entry("a", 3), entry("b", 1), entry("c", 2), entry("d", 4)];
const loaded = {
	a: details("a", 20, 10, 250, false),
	b: details("b", 10, 20, 150, true),
	c: details("c", 30, 10, 300, true),
	// d: details not loaded yet
};
const ids = (list: MatchListEntry[]) => list.map((match) => match.matchId);

describe("sortMatches", () => {
	test("orders by start time either way", () => {
		expect(ids(sortMatches(entries, loaded, "newest"))).toEqual(["d", "a", "c", "b"]);
		expect(ids(sortMatches(entries, loaded, "oldest"))).toEqual(["b", "c", "a", "d"]);
	});

	test("stat sorts put the best first and unloaded matches last", () => {
		expect(ids(sortMatches(entries, loaded, "kd"))).toEqual(["c", "a", "b", "d"]);
		expect(ids(sortMatches(entries, loaded, "kills"))).toEqual(["c", "a", "b", "d"]);
		expect(ids(sortMatches(entries, loaded, "acs"))).toEqual(["c", "a", "b", "d"]);
	});

	test("wins first, newest first within each, deathmatch with the unknowns", () => {
		const withDeathmatch = { ...loaded, d: details("d", 40, 5, 400, null) };
		expect(ids(sortMatches(entries, withDeathmatch, "result"))).toEqual(["c", "b", "a", "d"]);
	});

	test("never drops or mutates the list", () => {
		const copy = [...entries];
		expect(sortMatches(entries, {}, "kd")).toHaveLength(4);
		expect(entries).toEqual(copy);
	});
});
