import { expect, test } from "bun:test";
import { isLikelyDodged, matchesNeedingDetails, matchOutcome, relativeDay, savedMatchList, savedMatchMessages, savedMatchSpeakers, savedSenderName, savedSenderOutsideParty, savedSenderSide, savedSpeakerRoster, summarizeSavedMatch, withFetchedDetails } from "./saved-match-history";
import type { ChatMessage, SavedChatMatch, SavedMatchDetails } from "@/types/chat";

const match: SavedChatMatch = {
  matchUuid: "match-a", updatedAt: 1,
  messages: [
    { id: "team", conversationId: "match-a-blue@ares-coregame.ap", timestamp: "2" },
    { id: "all", conversationId: "match-a-all@ares-coregame.ap", timestamp: "1" },
    { id: "pregame", conversationId: "match-b-blue@ares-pregame.ap", timestamp: "3" },
  ] as ChatMessage[],
};

test("saved history separates Team and All and excludes another match", () => {
  expect(savedMatchMessages(match, "team").map(m => m.id)).toEqual(["team"]);
  expect(savedMatchMessages(match, "all").map(m => m.id)).toEqual(["all"]);
});

test("saved history does not appear in private or party chat", () => {
  expect(savedMatchMessages(match, "friends")).toEqual([]);
  expect(savedMatchMessages(match, "party")).toEqual([]);
  expect(savedMatchMessages(undefined, "team")).toEqual([]);
});

const line = (id: string, room: "blue" | "all", at: number, senderName: string, body: string) =>
  ({ id, conversationId: `m1-${room}@ares-coregame.ap`, timestamp: String(at), sender: senderName, senderName, body }) as ChatMessage;

const older: SavedChatMatch = {
  matchUuid: "m1", updatedAt: 50,
  messages: [line("1", "blue", 10, "Ally", "rotate b"), line("2", "all", 20, "Enemy", "gg"), line("3", "blue", 30, "Ally", "nice")],
};
const newer: SavedChatMatch = { matchUuid: "m2", updatedAt: 900, messages: [] };

test("summary counts each room, speakers, and shows the viewed room's last line", () => {
  const team = summarizeSavedMatch(older, "team");
  expect([team.team, team.all, team.speakers, team.at, team.last?.body]).toEqual([2, 1, 2, 30, "nice"]);
  expect(summarizeSavedMatch(older, "all").last?.body).toBe("gg");
  expect(summarizeSavedMatch(newer, "team")).toMatchObject({ at: 900, last: null, team: 0 });
});

test("list is newest first and search matches text or speaker", () => {
  expect(savedMatchList([older, newer], "team").map(m => m.matchUuid)).toEqual(["m2", "m1"]);
  expect(savedMatchList([older, newer], "team", " ROTATE ").map(m => m.matchUuid)).toEqual(["m1"]);
  expect(savedMatchList([older, newer], "team", "enemy").map(m => m.matchUuid)).toEqual(["m1"]);
  expect(savedMatchList([older, newer], "team", "nothing")).toEqual([]);
});

test("agent select lines count as Team, and a match with nothing else is soon treated as dodged", () => {
  const pregame = { ...line("p", "blue", 5, "Ally", "smokes?"), conversationId: "m1-blue@ares-pregame.ap", round: { phase: "pregame" } } as ChatMessage;
  const dodged: SavedChatMatch = { matchUuid: "m1", updatedAt: 0, messages: [pregame] };
  expect(savedMatchMessages(dodged, "team").map(m => m.id)).toEqual(["p"]);
  expect(isLikelyDodged(dodged, 60_000)).toBe(false);
  expect(isLikelyDodged(dodged, 3 * 60 * 60_000)).toBe(true);
  expect(isLikelyDodged({ ...older, messages: [pregame, ...older.messages] }, 3 * 60 * 60_000)).toBe(false);
});

test("relative day labels today and yesterday only", () => {
  const now = new Date(2026, 10, 1, 15).getTime();
  expect(relativeDay(new Date(2026, 10, 1, 0, 5).getTime(), now)).toBe("today");
  expect(relativeDay(new Date(2026, 9, 31, 23).getTime(), now)).toBe("yesterday");
  expect(relativeDay(new Date(2026, 9, 30, 23).getTime(), now)).toBeNull();
});

const details = (won: boolean | null, roundsWon: number, roundsLost: number): SavedMatchDetails => ({
  mapId: "/Game/Maps/Ascent/Ascent", queueId: "competitive", gameMode: "", agentId: "a",
  won, roundsWon, roundsLost, startMillis: 5, speakers: [],
});

test("outcome reads win, loss, draw, or nothing without a team result", () => {
  expect(matchOutcome(details(true, 13, 9))).toBe("win");
  expect(matchOutcome(details(false, 9, 13))).toBe("loss");
  expect(matchOutcome(details(false, 12, 12))).toBe("draw");
  expect(matchOutcome(details(null, 0, 0))).toBeNull();
  expect(matchOutcome(undefined)).toBeNull();
});

test("saved details are kept, fetched ones fill gaps, and only gaps need lookups", () => {
  const saved = { ...older, details: details(true, 13, 9) };
  const merged = withFetchedDetails([saved, newer], new Map([["m1", details(false, 1, 13)], ["m2", details(true, 13, 2)]]));
  expect(merged[0]).toBe(saved);
  expect(merged[1]!.details?.roundsLost).toBe(2);
  expect(matchesNeedingDetails([saved, newer, { ...newer, matchUuid: "m3", updatedAt: 1000 }])).toEqual(["m3", "m2"]);
});

test("summary uses the match start time once details exist", () => {
  expect(summarizeSavedMatch({ ...older, details: details(true, 13, 9) }, "team")).toMatchObject({ at: 5 });
});

test("details saved before speakers were kept are looked up once more and replaced", () => {
  const { speakers: _, ...withoutSpeakers } = details(true, 13, 9);
  const stale = { ...older, details: withoutSpeakers };
  expect(matchesNeedingDetails([stale])).toEqual([stale.matchUuid]);
  const fresh = { ...details(true, 13, 9), speakers: [{ puuid: "abc", name: "Ally#NA1", agentId: "agent" }] };
  const [merged] = withFetchedDetails([stale], new Map([[stale.matchUuid, fresh]]));
  expect(merged!.details).toBe(fresh);
  expect(withFetchedDetails([stale], new Map())[0]).toBe(stale);
});

test("saved speakers resolve sender names and agents by PUUID", () => {
  const roster = savedSpeakerRoster([{ puuid: "ABC", name: "Ally#NA1", agentId: "" }]);
  expect(roster.get("abc")).toEqual({ name: "Ally#NA1", agentId: null, cardId: null });
  expect(savedSpeakerRoster(undefined).size).toBe(0);
});

test("saved line senders use the saved Riot ID and never show a raw PUUID", () => {
  const puuid = "869d5298-db1d-54cc-bcaf-6c2a8bb1b6a1";
  const line = { sender: `${puuid}@ap1.pvp.net`, senderName: puuid } as ChatMessage;
  const withSpeakers = { ...details(true, 13, 9), speakers: [{ puuid, name: "Ally#NA1", agentId: "" }] };
  expect(savedSenderName(line, withSpeakers.speakers)).toBe("Ally#NA1");
  expect(savedSenderName(line, details(true, 13, 9).speakers)).toBe("");
  expect(savedSenderName({ ...line, senderName: "Named#1" } as ChatMessage, undefined)).toBe("Named#1");
});

test("speakers captured in the match name senders offline; match details fill in over them", () => {
  const captured = { ...older, speakers: [{ puuid: "ABC", name: "Duo#NA1", agentId: "" }] };
  expect(savedMatchSpeakers(captured)).toEqual([{ puuid: "abc", name: "Duo#NA1", agentId: "" }]);
  expect(summarizeSavedMatch(captured, "team").roster[0]?.name).toBe("Duo#NA1");
  const withDetails = {
    ...captured,
    details: { ...details(true, 13, 9), speakers: [{ puuid: "abc", name: "", agentId: "agent-1" }] },
  };
  expect(savedMatchSpeakers(withDetails)).toEqual([{ puuid: "abc", name: "Duo#NA1", agentId: "agent-1" }]);
  expect(savedMatchSpeakers(undefined)).toEqual([]);
});

test("saved All chat lines know their side, and older matches without it are looked up once more", () => {
  const withSpeakers = (ally?: boolean): SavedChatMatch => ({
    ...older,
    details: { ...details(true, 13, 9), speakers: [{ puuid: "enemy", name: "Enemy#1", agentId: "", ally, inMyParty: false }] },
  });
  const gg = older.messages[1]!;
  expect(savedSenderSide(gg, savedMatchSpeakers(withSpeakers(false)))).toBe("enemy");
  expect(savedSenderSide(gg, savedMatchSpeakers(withSpeakers(true)))).toBe("ally");
  expect(savedSenderSide(gg, savedMatchSpeakers(withSpeakers()))).toBeNull();

  expect(matchesNeedingDetails([withSpeakers(false)])).toEqual([]);
  expect(matchesNeedingDetails([withSpeakers()])).toEqual(["m1"]);

  const fresh = withSpeakers(false).details!;
  expect(withFetchedDetails([withSpeakers()], new Map([["m1", fresh]]))[0]!.details).toBe(fresh);
});

test("a sender only counts as outside your party when match details say so", () => {
  const gg = older.messages[1]!;
  const speaker = (inMyParty?: boolean) => ({ puuid: "enemy", name: "Enemy#1", agentId: "", ally: true, inMyParty });
  const outside = (live?: boolean, fetched?: boolean) =>
    savedSenderOutsideParty(gg, savedMatchSpeakers({
      ...older, speakers: [speaker(live)], details: { ...details(true, 13, 9), speakers: [speaker(fetched)] },
    }));
  expect(outside(undefined, false)).toBe(true);
  expect(outside(undefined, true)).toBe(false);
  expect(outside(true, false)).toBe(false);
  expect(outside()).toBe(false);
  expect(savedSenderOutsideParty(gg, [])).toBe(false);
  expect(matchesNeedingDetails([{ ...older, details: { ...details(true, 13, 9), speakers: [speaker()] } }])).toEqual(["m1"]);
});
