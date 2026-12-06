import type { SeasonAsset } from "@/util/valorant-assets";

export type BloomlineStat = { numberId: string; moduleId: string | null; value: number };
export type BloomlineAgent = {
  agentId: string;
  level: number | null;
  previousLevel?: number | null;
  longLevel: number | null;
  points: number | null;
  stats: BloomlineStat[] | null;
};
export type BloomlineResponse = {
  success: boolean;
  puuid?: string;
  agents?: BloomlineAgent[];
  code?: string;
  error?: string;
  retryInSeconds?: number;
};

/**
 * Mastery Points (MP) required for each seasonal Act Level (1–10) in VALORANT's
 * Agent Mastery system. Level N requires `ACT_LEVEL_MP[N - 1]` MP.
 */
export const ACT_LEVEL_MP = [
  2_000, 8_500, 9_300, 10_500, 12_000, 13_800, 15_800, 17_900, 20_100, 22_500,
] as const;

export const MAX_ACT_LEVEL = ACT_LEVEL_MP.length;
export const PORTRAIT_UPGRADE_LEVELS = [1, 4, 7, 10] as const;

export type PortraitUpgradeStatus = "unlocked" | "carried" | "locked";

export type PortraitUpgradeTier = {
  level: (typeof PORTRAIT_UPGRADE_LEVELS)[number];
  cumulativeMp: number;
  status: PortraitUpgradeStatus;
};

export type ActLevelProgressView = {
  level: number | null;
  points: number | null;
  nextLevelTarget: number | null;
  maxed: boolean;
  /** Fill ratio [0, 1] for each of the 10 Act Level segments. */
  segments: number[];
};

export type MasteryRewardIcon =
  | "spray"
  | "title"
  | "card"
  | "stat"
  | "quote"
  | "frame"
  | "background"
  | "skin"
  | "buddy"
  | "pose"
  | "animatedCard";

export type MasteryRewardItem = {
  id: string;
  labelKey: string;
  icon: MasteryRewardIcon;
  cost: number;
};

export type MasteryRewardStage = {
  level: number;
  items: readonly MasteryRewardItem[];
};

export type MasteryRewardStageView = MasteryRewardStage & {
  reached: boolean;
};

/**
 * Patch 13.06 Agent Mastery Lifetime Level Reward Track (stages 5, 10, 15, 20, 25, 30).
 * Each stage unlocks in-game Kingdom Credit purchases for that agent.
 */
export const MASTERY_REWARD_STAGES: readonly MasteryRewardStage[] = [
  {
    level: 5,
    items: [
      { id: "lv5-spray", labelKey: "rewardSpray", icon: "spray", cost: 4_000 },
      { id: "lv5-title", labelKey: "rewardPlayerTitle", icon: "title", cost: 2_500 },
      { id: "lv5-card", labelKey: "rewardPlayerCard", icon: "card", cost: 4_500 },
      { id: "lv5-stat-kd", labelKey: "rewardStatKd", icon: "stat", cost: 2_500 },
      { id: "lv5-quote", labelKey: "rewardQuote", icon: "quote", cost: 5_000 },
    ],
  },
  {
    level: 10,
    items: [
      { id: "lv10-stat-mvps", labelKey: "rewardStatMvps", icon: "stat", cost: 2_500 },
      { id: "lv10-frame2", labelKey: "rewardFrame2", icon: "frame", cost: 2_500 },
      { id: "lv10-stat-hs", labelKey: "rewardStatHeadshots", icon: "stat", cost: 2_500 },
      { id: "lv10-role-bg", labelKey: "rewardRoleBackground", icon: "background", cost: 6_000 },
      { id: "lv10-card", labelKey: "rewardPlayerCard", icon: "card", cost: 4_500 },
    ],
  },
  {
    level: 15,
    items: [
      { id: "lv15-skin", labelKey: "rewardSidearmSkin", icon: "skin", cost: 8_000 },
      { id: "lv15-quote", labelKey: "rewardQuote", icon: "quote", cost: 5_000 },
      { id: "lv15-spray", labelKey: "rewardSpray", icon: "spray", cost: 4_000 },
      { id: "lv15-stat-fb", labelKey: "rewardStatFirstBloods", icon: "stat", cost: 2_500 },
    ],
  },
  {
    level: 20,
    items: [
      { id: "lv20-buddy", labelKey: "rewardGunBuddy", icon: "buddy", cost: 5_500 },
      { id: "lv20-stat-wr", labelKey: "rewardStatWinRate", icon: "stat", cost: 2_500 },
      { id: "lv20-title", labelKey: "rewardPlayerTitle", icon: "title", cost: 2_500 },
      { id: "lv20-val-bg", labelKey: "rewardValorantBackground", icon: "background", cost: 6_000 },
      { id: "lv20-frame3", labelKey: "rewardFrame3", icon: "frame", cost: 5_000 },
    ],
  },
  {
    level: 25,
    items: [
      { id: "lv25-spray", labelKey: "rewardSpray", icon: "spray", cost: 4_000 },
      { id: "lv25-stat-clutches", labelKey: "rewardStatClutches", icon: "stat", cost: 2_500 },
      { id: "lv25-lore-bg", labelKey: "rewardLoreBackground", icon: "background", cost: 6_000 },
      { id: "lv25-pose", labelKey: "rewardAgentPose", icon: "pose", cost: 7_500 },
    ],
  },
  {
    level: 30,
    items: [
      { id: "lv30-title", labelKey: "rewardPlayerTitle", icon: "title", cost: 2_500 },
      { id: "lv30-quote", labelKey: "rewardQuote", icon: "quote", cost: 5_000 },
      { id: "lv30-stat-aces", labelKey: "rewardStatAces", icon: "stat", cost: 2_500 },
      { id: "lv30-anim-card", labelKey: "rewardAnimatedMasteryCard", icon: "animatedCard", cost: 7_500 },
      { id: "lv30-frame4", labelKey: "rewardFrame4", icon: "frame", cost: 7_500 },
    ],
  },
] as const;

export const masteryRewardTrack = (longLevel: number | null): MasteryRewardStageView[] =>
  MASTERY_REWARD_STAGES.map((stage) => ({
    ...stage,
    reached: longLevel !== null && longLevel >= stage.level,
  }));

/** Cumulative MP from Act start needed to reach Act Level `level` (1..10). */
export const cumulativeMpForActLevel = (level: number): number => {
  const clamped = Math.max(0, Math.min(MAX_ACT_LEVEL, Math.floor(level)));
  let total = 0;
  for (let i = 0; i < clamped; i++) total += ACT_LEVEL_MP[i];
  return total;
};

/**
 * Computes Act Level progress bar fills and the next-level MP target.
 * Riot reports `points` as MP earned toward the next Act Level when below max.
 */
export const actLevelProgress = (
  level: number | null,
  points: number | null,
): ActLevelProgressView => {
  if (level === null) {
    return {
      level: null,
      points,
      nextLevelTarget: null,
      maxed: false,
      segments: Array<number>(MAX_ACT_LEVEL).fill(0),
    };
  }
  const safeLevel = Math.max(0, Math.floor(level));
  if (safeLevel >= MAX_ACT_LEVEL) {
    return {
      level: safeLevel,
      points,
      nextLevelTarget: null,
      maxed: true,
      segments: Array<number>(MAX_ACT_LEVEL).fill(1),
    };
  }
  const nextLevelTarget = ACT_LEVEL_MP[safeLevel];
  const segments = Array.from({ length: MAX_ACT_LEVEL }, (_, index) => {
    if (index < safeLevel) return 1;
    if (index === safeLevel) {
      if (points === null || nextLevelTarget <= 0) return 0;
      return Math.min(1, Math.max(0, points / nextLevelTarget));
    }
    return 0;
  });
  return {
    level: safeLevel,
    points,
    nextLevelTarget,
    maxed: false,
    segments,
  };
};

/**
 * Portrait Upgrades unlock at Act Levels 1, 4, 7 and 10.
 * Upgrades reached in the previous Act stay carried over on the portrait.
 */
export const portraitUpgradeState = (
  milestone: number,
  level: number | null,
  previousLevel: number | null | undefined,
): PortraitUpgradeStatus => {
  if (level !== null && level >= milestone) return "unlocked";
  if (previousLevel !== null && previousLevel !== undefined && previousLevel >= milestone) {
    return "carried";
  }
  return "locked";
};

export const portraitUpgrades = (
  level: number | null,
  previousLevel: number | null | undefined,
): PortraitUpgradeTier[] =>
  PORTRAIT_UPGRADE_LEVELS.map((milestone) => ({
    level: milestone,
    cumulativeMp: cumulativeMpForActLevel(milestone),
    status: portraitUpgradeState(milestone, level, previousLevel),
  }));

/** End timestamp (ms) of the Act that contains `now`, or null when unavailable. */
export const activeActEndMillis = (
  seasons: Map<string, SeasonAsset>,
  now: number,
): number | null => {
  let best: number | null = null;
  for (const season of seasons.values()) {
    if (season.startMillis <= now && now < season.endMillis) {
      if (best === null || season.endMillis < best) best = season.endMillis;
    }
  }
  return best;
};

/** Formats remaining Act time as `31d 8:01:57` (or `8:01:57` under 1 day). */
export const formatActCountdown = (endMillis: number | null, now: number): string | null => {
  if (endMillis === null || !Number.isFinite(endMillis)) return null;
  const remainingSec = Math.floor((endMillis - now) / 1000);
  if (remainingSec <= 0) return null;
  const days = Math.floor(remainingSec / 86_400);
  const hours = Math.floor((remainingSec % 86_400) / 3_600);
  const minutes = Math.floor((remainingSec % 3_600) / 60);
  const seconds = remainingSec % 60;
  const pad = (n: number) => String(n).padStart(2, "0");
  const clock = `${hours}:${pad(minutes)}:${pad(seconds)}`;
  return days > 0 ? `${days}d ${clock}` : clock;
};

export const bloomlineAgentRows = (
  agents: BloomlineAgent[],
  names: Map<string, string>,
  query: string,
) => {
  const wanted = query.trim().toLocaleLowerCase();
  return agents
    .filter(
      (agent) =>
        !wanted ||
        names.get(agent.agentId)?.toLocaleLowerCase().includes(wanted) ||
        agent.agentId.toLocaleLowerCase().includes(wanted),
    )
    .sort((a, b) =>
      (names.get(a.agentId) ?? a.agentId).localeCompare(names.get(b.agentId) ?? b.agentId),
    );
};

export const selectedBloomlineAgent = (agents: BloomlineAgent[], selected: string | null) =>
  agents.find((agent) => agent.agentId === selected)?.agentId ?? agents[0]?.agentId ?? null;

export const acceptedBloomlineDetail = (
  response: BloomlineResponse,
  owner: string,
  agentId: string,
) =>
  response.success && response.puuid === owner
    ? (response.agents?.find((agent) => agent.agentId === agentId) ?? null)
    : null;

export type BloomlineSort = "lifetime" | "act" | "name";

/**
 * The agent list in the chosen order. Lifetime and Act sort highest first, with
 * unknown levels last and the name breaking ties, so the order never jumps.
 */
export const sortBloomlineRows = (
  rows: BloomlineAgent[],
  sort: BloomlineSort,
  names: Map<string, string>,
) => {
  const name = (agent: BloomlineAgent) => names.get(agent.agentId) ?? agent.agentId;
  const byName = (a: BloomlineAgent, b: BloomlineAgent) => name(a).localeCompare(name(b));
  if (sort === "name") return [...rows].sort(byName);
  const key = (agent: BloomlineAgent) =>
    (sort === "lifetime" ? agent.longLevel : agent.level) ?? Number.NEGATIVE_INFINITY;
  const second = (agent: BloomlineAgent) =>
    (sort === "lifetime" ? agent.level : agent.longLevel) ?? Number.NEGATIVE_INFINITY;
  return [...rows].sort(
    (a, b) => key(b) - key(a) || second(b) - second(a) || byName(a, b),
  );
};

/** The reward stage shown first: the next one not reached, else the last. */
export const defaultRewardStage = (stages: readonly MasteryRewardStageView[]) =>
  stages.find((stage) => !stage.reached)?.level ?? stages[stages.length - 1]?.level ?? null;

/** How far along the 5→30 reward line the Lifetime Level sits, 0..1. */
export const rewardLineFill = (longLevel: number | null, stages: readonly MasteryRewardStage[]) => {
  const first = stages[0]?.level;
  const last = stages[stages.length - 1]?.level;
  if (longLevel === null || first === undefined || last === undefined || last <= first) return 0;
  return Math.min(1, Math.max(0, (longLevel - first) / (last - first)));
};

const channel = (value: number) => {
  const c = value / 255;
  return c <= 0.03928 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4;
};
const luminance = ([r, g, b]: number[]) => 0.2126 * channel(r) + 0.7152 * channel(g) + 0.0722 * channel(b);

/**
 * The agent's colour for bars and reached stages: the brightest of their
 * valorant-api.com gradient colours (`rrggbbaa`), lightened toward white until
 * it stands out on the dark page. Some agents' gradients are nearly black.
 */
export const agentAccent = (gradient: readonly string[] | undefined, fallback = "#c347c7") => {
  const colors = (gradient ?? [])
    .filter((hex) => /^[0-9a-f]{6}([0-9a-f]{2})?$/i.test(hex))
    .map((hex) => [0, 2, 4].map((at) => parseInt(hex.slice(at, at + 2), 16)));
  if (colors.length === 0) return fallback;
  let rgb = colors.reduce((best, color) => (luminance(color) > luminance(best) ? color : best));
  for (let step = 0; step < 10 && luminance(rgb) < 0.28; step++) {
    rgb = rgb.map((value) => Math.round(value + (255 - value) * 0.18));
  }
  return `#${rgb.map((value) => value.toString(16).padStart(2, "0")).join("")}`;
};
