import { expect, test } from "bun:test";
import type { LiveGameResponse } from "@/types/live-game";
import { endedMatchFrom, mergeResult, resultComplete, signedRr, startsAnotherMatch } from "./last-match-result";

type Snapshot = Extract<LiveGameResponse, { success: true }>;

const snapshot = (state: Snapshot["state"], id?: string): Snapshot =>
	({
		success: true,
		state,
		rosterKey: `${state}:${id ?? ""}`,
		match: id ? { id, mapId: "/Game/Maps/Ascent/Ascent", modeId: null, queueId: "competitive", score: { ally: 12, enemy: 9 } } : null,
		teams: [],
		events: [],
		players: [],
	}) as unknown as Snapshot;

test("a match ends when core game gives way to a lobby or the menus", () => {
	const ended = endedMatchFrom(snapshot("coregame", "m1"), snapshot("party"), 5);
	expect(ended).toEqual({ id: "m1", queueId: "competitive", mapId: "/Game/Maps/Ascent/Ascent", score: { ally: 12, enemy: 9 }, endedAt: 5 });
	expect(endedMatchFrom(snapshot("coregame", "m1"), snapshot("idle"))?.id).toBe("m1");
	// Still playing, or never was.
	expect(endedMatchFrom(snapshot("coregame", "m1"), snapshot("coregame", "m1"))).toBeNull();
	expect(endedMatchFrom(snapshot("pregame", "m1"), snapshot("party"))).toBeNull();
	expect(endedMatchFrom(null, snapshot("party"))).toBeNull();
});

test("the card goes when another match starts, not while core game still serves the old one", () => {
	const ended = endedMatchFrom(snapshot("coregame", "m1"), snapshot("party"))!;
	expect(startsAnotherMatch(ended, snapshot("coregame", "m1"))).toBe(false);
	expect(startsAnotherMatch(ended, snapshot("party"))).toBe(false);
	expect(startsAnotherMatch(ended, snapshot("pregame", "m2"))).toBe(true);
});

test("a competitive result waits for its RR; others only for the result", () => {
	const won = { result: "win" as const, score: { ally: 13, enemy: 9 }, rr: null };
	expect(resultComplete("competitive", won)).toBe(false);
	expect(resultComplete("unrated", won)).toBe(true);
	const rr = { earned: 21, before: 90, after: 11, tierBefore: 12, tierAfter: 13, performanceBonus: null, afkPenalty: null, derankProtected: false };
	const merged = mergeResult(won, { result: null, score: null, rr });
	expect(merged).toEqual({ ...won, rr });
	expect(resultComplete("Competitive", merged)).toBe(true);
	expect(resultComplete("unrated", null)).toBe(false);
});

test("RR reads with its sign", () => {
	expect(signedRr(21)).toBe("+21");
	expect(signedRr(-15)).toBe("\u221215");
	expect(signedRr(0)).toBe("0");
});
