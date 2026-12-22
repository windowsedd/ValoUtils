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
const { LockStatus } = await import("./live-scout-table");
if (!storage) Reflect.deleteProperty(globalThis, "localStorage");

void i18n.use(initReactI18next).init({
  lng: "en",
  fallbackLng: "en",
  resources: { en: { translation: en } },
  initImmediate: false,
});

const lock: LiveGameEvent = {
  id: "match:player:agent",
  kind: "agent-lock",
  observedAt: 1_800_000_000_000,
  playerId: "player",
  agentId: "agent",
  afterMs: 3_200,
  fast: true,
};
// In the match Riot sends no `selection`.
const inMatch = { puuid: "player", teamId: "Blue" } as LivePlayer;

describe("LockStatus in the match", () => {
  test("keeps the agent-select lock time", () => {
    const fast = renderToStaticMarkup(<LockStatus player={inMatch} lock={lock} />);
    expect(fast).toContain('data-lock="fast"');
    expect(fast).toContain("Instalock · 3 s");

    const slow = renderToStaticMarkup(<LockStatus player={inMatch} lock={{ ...lock, afterMs: 14_600, fast: false }} />);
    expect(slow).toContain('data-lock="locked"');
    expect(slow).toContain("Locked · 15 s");

    const untimed = renderToStaticMarkup(<LockStatus player={inMatch} lock={{ ...lock, afterMs: null, fast: false }} />);
    expect(untimed).toContain(">Locked<");
  });
});
