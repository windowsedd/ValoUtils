import { describe, expect, test } from "bun:test";
import type { FriendMatch } from "@/types/friend-profile";
import type { MatchDetails } from "@/types/matches";
import { dayStart, matchOutcome, summarizeToday } from "./career-today";

const at = (day: number, hour: number) => new Date(2026, 11, day, hour).getTime();
const match = (matchId: string, startMillis: number, rrEarned: number | null = null): FriendMatch => ({
	matchId, startMillis, queueId: rrEarned === null ? "swiftplay" : "competitive", tierBefore: null, tierAfter: null, rankedRatingAfter: null, rrEarned,
});
const board = (kills: number, deaths: number, red: boolean, blue: boolean) => ({
	teams: [{ teamId: "Red", won: red }, { teamId: "Blue", won: blue }],
	players: [{ subject: "ME", teamId: "Red", kills, deaths }],
}) as unknown as MatchDetails;

describe("today", () => {
	test("a day runs from 05:00 to 05:00", () => {
		expect(dayStart(at(27, 14))).toBe(at(27, 5));
		expect(dayStart(at(27, 5))).toBe(at(27, 5));
		// 1 am still belongs to the evening before.
		expect(dayStart(at(27, 1))).toBe(at(26, 5));
	});

	test("adds up results, RR and K/D of today's matches only", () => {
		const history = [match("c", at(27, 1), -15), match("b", at(26, 23), 21), match("a", at(26, 20)), match("old", at(26, 3), 30)];
		const today = summarizeToday(history, { a: board(10, 10, false, false), b: board(20, 10, true, false), c: board(6, 16, false, true), old: board(40, 1, true, false) }, "me", at(27, 2));
		expect(today.matches.map((entry) => [entry.match.matchId, entry.outcome])).toEqual([["a", "draw"], ["b", "win"], ["c", "loss"]]);
		expect([today.wins, today.losses, today.draws, today.rr, today.kd, today.more]).toEqual([1, 1, 1, 6, 1, false]);
	});

	test("unknown stays unknown: no RR posted, nothing loaded, or a mode without teams", () => {
		const today = summarizeToday([match("a", at(27, 12))], {}, "me", at(27, 13));
		expect([today.rr, today.kd, today.matches[0]!.outcome]).toEqual([null, null, null]);
		const deathmatch = { teams: ["ME", "x", "y"].map((teamId) => ({ teamId, won: teamId === "x" })), players: [{ subject: "ME", teamId: "ME", kills: 1, deaths: 1 }] };
		expect(matchOutcome(deathmatch as unknown as MatchDetails, "me")).toBe("none");
	});
});
