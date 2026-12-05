import { describe, expect, test } from "bun:test";
import {
  acceptedBloomlineDetail,
  actLevelProgress,
  activeActEndMillis,
  bloomlineAgentRows,
  cumulativeMpForActLevel,
  formatActCountdown,
  masteryRewardTrack,
  portraitUpgrades,
  selectedBloomlineAgent,
  type BloomlineAgent,
} from "./bloomline-state";

const agent = (agentId: string, level: number | null): BloomlineAgent => ({
  agentId,
  level,
  previousLevel: null,
  longLevel: null,
  points: null,
  stats: null,
});

describe("Bloomline agent selection", () => {
  const agents = [agent("jett", 0), agent("sage", null)];
  const names = new Map([
    ["jett", "Jett"],
    ["sage", "Sage"],
  ]);
  test("filters by localized names without dropping zero or missing progress", () => {
    expect(bloomlineAgentRows(agents, names, " JE ").map((row) => row.agentId)).toEqual(["jett"]);
    expect(bloomlineAgentRows(agents, names, "")).toHaveLength(2);
    expect(bloomlineAgentRows(agents, new Map(), "JETT").map((row) => row.agentId)).toEqual([
      "jett",
    ]);
  });
  test("keeps a valid selection and falls back when it leaves the roster", () => {
    expect(selectedBloomlineAgent(agents, "sage")).toBe("sage");
    expect(selectedBloomlineAgent(agents, "missing")).toBe("jett");
    expect(selectedBloomlineAgent([], "jett")).toBeNull();
  });
  test("rejects details for another account or a superseded selection", () => {
    const response = { success: true, puuid: "me", agents: [agent("jett", 0)] };
    expect(acceptedBloomlineDetail(response, "me", "jett")?.level).toBe(0);
    expect(acceptedBloomlineDetail(response, "other", "jett")).toBeNull();
    expect(acceptedBloomlineDetail(response, "me", "sage")).toBeNull();
    expect(acceptedBloomlineDetail({ ...response, success: false }, "me", "jett")).toBeNull();
  });
});

describe("Bloomline Act Levels and Portrait Upgrades", () => {
  test("computes cumulative MP totals matching Patch 13.06 milestones", () => {
    expect(cumulativeMpForActLevel(1)).toBe(2_000);
    expect(cumulativeMpForActLevel(4)).toBe(30_300);
    expect(cumulativeMpForActLevel(7)).toBe(71_900);
    expect(cumulativeMpForActLevel(10)).toBe(132_400);
  });

  test("computes Act Level 5 segment fill against the Level 6 target (13,800 MP)", () => {
    const progress = actLevelProgress(5, 10_016);
    expect(progress.nextLevelTarget).toBe(13_800);
    expect(progress.maxed).toBe(false);
    expect(progress.segments.slice(0, 5)).toEqual([1, 1, 1, 1, 1]);
    expect(progress.segments[5]).toBeCloseTo(10_016 / 13_800, 4);
    expect(progress.segments.slice(6)).toEqual([0, 0, 0, 0]);
  });

  test("marks Portrait Upgrades as unlocked, carried over from last Act, or locked", () => {
    const tiers = portraitUpgrades(5, 8);
    expect(tiers.map((tier) => [tier.level, tier.status, tier.cumulativeMp])).toEqual([
      [1, "unlocked", 2_000],
      [4, "unlocked", 30_300],
      [7, "carried", 71_900],
      [10, "locked", 132_400],
    ]);
  });

  test("formats active Act countdown from season window", () => {
    const now = Date.UTC(2026, 11, 5, 12, 0, 0);
    const end = now + (31 * 86_400 + 8 * 3_600 + 60 + 57) * 1_000;
    const seasons = new Map([["act", { label: "V26A6", startMillis: now - 10_000, endMillis: end }]]);
    expect(activeActEndMillis(seasons, now)).toBe(end);
    expect(formatActCountdown(end, now)).toBe("31d 8:01:57");
    expect(formatActCountdown(now - 1, now)).toBeNull();
  });

  test("marks Lifetime Level Reward Track stages 5–30 reached or not reached", () => {
    const stages = masteryRewardTrack(13);
    expect(stages.map((stage) => [stage.level, stage.reached, stage.items.length])).toEqual([
      [5, true, 5],
      [10, true, 5],
      [15, false, 4],
      [20, false, 5],
      [25, false, 4],
      [30, false, 5],
    ]);
    expect(masteryRewardTrack(null).every((stage) => !stage.reached)).toBe(true);
  });
});
