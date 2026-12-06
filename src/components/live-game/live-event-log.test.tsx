import { describe, expect, test } from "bun:test";
import i18n from "i18next";
import { renderToStaticMarkup } from "react-dom/server";
import { initReactI18next } from "react-i18next";
import en from "@/i18n/locales/en.json";
import type { LiveGameEvent, LivePlayer } from "@/types/live-game";

// The app's asset helpers initialize i18n from browser storage at import time.
const storage = Object.getOwnPropertyDescriptor(globalThis, "localStorage");
if (!storage) {
  Object.defineProperty(globalThis, "localStorage", {
    configurable: true,
    value: { getItem: () => null },
  });
}
const { LiveEventLog, alliedLockEvents } = await import("./live-event-log");
if (!storage) Reflect.deleteProperty(globalThis, "localStorage");

void i18n.use(initReactI18next).init({
  lng: "en",
  fallbackLng: "en",
  resources: { en: { translation: en } },
  initImmediate: false,
});

const event: LiveGameEvent = {
  id: "match:player:agent",
  kind: "agent-lock",
  observedAt: 1_800_000_000_000,
  playerId: "player",
  agentId: "agent",
};
const player = {
  puuid: "PLAYER",
  gameName: "Oneki",
  tagLine: "TW",
  incognito: false,
  teamId: "Ally",
} as LivePlayer;
const agents = new Map([["agent", { name: "Jett", icon: "" }]]);

describe("LiveEventLog", () => {
  const lockFor = (playerId: string): LiveGameEvent => ({ ...event, id: playerId, playerId });
  // The tab carries the count now; the panel shows one row per allied lock.
  const eventCount = (markup: string) => String((markup.match(/<li\b/g) ?? []).length);

  test("excludes enemy and unknown locks from both pregame entries and count", () => {
    const players = [
      player,
      { ...player, puuid: "self", gameName: "Me", isSelf: true },
      { ...player, puuid: "enemy", gameName: "Opponent", teamId: "Enemy" },
      { ...player, puuid: "unknown", gameName: "Unknown", teamId: null },
    ];
    const markup = renderToStaticMarkup(<LiveEventLog events={[event, ...["self", "enemy", "unknown", "missing"].map(lockFor)]} players={players} agents={agents} />);
    expect(markup).toContain("Oneki#TW locked Jett");
    expect(markup).toContain("Me#TW locked Jett");
    expect(markup).not.toContain("Opponent");
    expect(markup).not.toContain("Unknown#TW");
    expect(markup).not.toContain("Hidden Player locked Jett");
    expect(eventCount(markup)).toBe("2");
  });

  for (const teamId of ["Red", "Blue"]) {
    test(`keeps allied locks after entering coregame on ${teamId}`, () => {
      const players = [
        { ...player, teamId },
        { ...player, puuid: "self", gameName: "Me", teamId, isSelf: true },
        { ...player, puuid: "enemy", gameName: "Opponent", teamId: teamId === "Red" ? "Blue" : "Red" },
      ];
      const markup = renderToStaticMarkup(<LiveEventLog events={[event, lockFor("self"), lockFor("enemy")]} players={players} agents={agents} />);
      expect(markup).toContain("Oneki#TW locked Jett");
      expect(markup).toContain("Me#TW locked Jett");
      expect(markup).not.toContain("Opponent");
      expect(eventCount(markup)).toBe("2");
    });
  }

  test("shows the empty state and zero count for enemy-only events", () => {
    const markup = renderToStaticMarkup(<LiveEventLog events={[event]} players={[{ ...player, teamId: "Enemy" }]} agents={agents} />);
    expect(markup).toContain("Agent locks will appear here.");
    expect(markup).not.toContain("locked Jett");
    expect(eventCount(markup)).toBe("0");
  });

  test("does not assume a coregame team is allied when the local player is missing", () => {
    const markup = renderToStaticMarkup(<LiveEventLog events={[event]} players={[{ ...player, teamId: "Blue" }]} agents={agents} />);
    expect(markup).not.toContain("locked Jett");
    expect(eventCount(markup)).toBe("0");
  });

  test("shows an agent lock with its original timestamp and player name", () => {
    const markup = renderToStaticMarkup(<LiveEventLog events={[event]} players={[player]} agents={agents} />);
    expect(markup).toContain("Oneki#TW locked Jett");
    expect(markup).toContain(new Date(event.observedAt).toISOString());
    expect(markup).toContain('role="log"');
  });

  test("keeps hidden players anonymous while allowing the local player", () => {
    const hidden = renderToStaticMarkup(<LiveEventLog events={[event]} players={[{ ...player, incognito: true }]} agents={agents} />);
    expect(hidden).toContain("Hidden Player locked Jett");
    expect(hidden).not.toContain("Oneki");
    const self = renderToStaticMarkup(<LiveEventLog events={[event]} players={[{ ...player, incognito: true, isSelf: true }]} agents={agents} />);
    expect(self).toContain("Oneki#TW locked Jett");
  });

  test("lists locks in the order they happened without mutating snapshot history", () => {
    // Given newest-first, the lock order still puts the first lock on top.
    const events = [{ ...event, id: "new", observedAt: event.observedAt + 5_000, agentId: "raze" }, event];
    const catalog = new Map([...agents, ["raze", { name: "Raze", icon: "" }]]);
    const markup = renderToStaticMarkup(<LiveEventLog events={events} players={[player]} agents={catalog} />);
    expect(markup.indexOf("locked Jett")).toBeLessThan(markup.indexOf("locked Raze"));
    expect(events[1]).toBe(event);
  });

  test("times locks from the start of agent select and marks instalocks", () => {
    const timed = [
      { ...event, afterMs: 2_000, fast: true },
      { ...event, id: "late", observedAt: event.observedAt + 20_000, agentId: "raze", afterMs: 22_000, fast: false },
    ];
    const catalog = new Map([...agents, ["raze", { name: "Raze", icon: "" }]]);
    const markup = renderToStaticMarkup(<LiveEventLog events={timed} players={[player]} agents={catalog} />);
    expect(markup).toContain("+2s");
    expect(markup).toContain("+22s");
    expect(markup).toContain('data-lock-fast="true"');
    // An untimed lock keeps its clock time instead of a guess.
    const untimed = renderToStaticMarkup(<LiveEventLog events={[event]} players={[player]} agents={agents} />);
    expect(untimed).not.toContain('data-lock-fast');
    expect(untimed).not.toMatch(/\+\d+s/);
  });

  test("is a tab panel list, not a sidebar", () => {
    const markup = renderToStaticMarkup(<LiveEventLog events={[event]} players={[player]} agents={agents} />);
    expect(markup).toContain("data-live-events");
    expect(markup).not.toContain("w-72");
    expect(markup).not.toContain("aria-expanded");
  });

  test("counts only allied locks for the tab badge", () => {
    const players = [player, { ...player, puuid: "enemy", teamId: "Enemy" }];
    expect(alliedLockEvents([event, lockFor("enemy"), lockFor("missing")], players)).toHaveLength(1);
  });

  test("has a useful empty state before any locks are seen", () => {
    const markup = renderToStaticMarkup(<LiveEventLog events={[]} players={[]} agents={agents} />);
    expect(markup).toContain("Agent locks will appear here.");
  });
});
