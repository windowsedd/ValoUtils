export type LiveState = "coregame" | "pregame" | "party" | "idle";

export type LiveGameEvent = {
  id: string;
  kind: "agent-lock";
  /** Unix milliseconds when the backend first observed the event. */
  observedAt: number;
  playerId: string;
  agentId: string;
  /** Ms after agent select began; null when ValoUtils wasn't watching from its start. */
  afterMs?: number | null;
  /** Locked within the first 5 s of agent select (an instalock). */
  fast?: boolean;
};

export type WeaponSkin = {
  skinId?: string;
  levelId?: string;
  chromaId?: string;
} | null;

export type LiveLoadout = {
  vandal: WeaponSkin;
  phantom: WeaponSkin;
  knife: WeaponSkin;
};

export type CompetitiveSeason = {
  seasonId: string;
  tier: number;
  rankedRating: number;
  wins: number;
  games: number;
  winsByTier: Record<string, number>;
};

export type LivePlayer = {
  puuid: string;
  gameName: string;
  tagLine: string;
  /** Riot team id ("Blue" / "Red") in coregame, agent team in pregame. */
  teamId: string | null;
  /** Agent select: "locked", "selected" (hovering) or "" (nothing picked yet). */
  selection?: string | null;
  characterId: string | null;
  cardId: string | null;
  /** Account level, or null when the player hides it. */
  level: number | null;
  currentTier: number;
  currentRR: number;
  peakTier: number;
  /** Competitive act/season UUID of the peak; resolved to a label client-side. */
  peakSeasonId: string | null;
  currentSeasonId: string | null;
  competitiveSeasons: CompetitiveSeason[];
  /** "Team 1" / "Team 2" … when a multi-player party is detected, else null. */
  party: string | null;
  isSelf: boolean;
  incognito: boolean;
  /** In your actual Riot party (or you). Incognito never hides these names. */
  inMyParty?: boolean;
  loadout: LiveLoadout | null;
};

export type LiveMatchContext = {
  id: string | null;
  mapId: string | null;
  modeId: string | null;
  queueId: string;
  phase: Exclude<LiveState, "idle">;
  /** Party is searching for a match (or one was just found). */
  inQueue?: boolean;
  /** Settings hide the enemy team during agent select. */
  enemiesHidden?: boolean;
  /** In a match: the live round score from your own chat presence. */
  score?: { ally: number; enemy: number };
  /** Agent select: when its countdown ends (Unix ms). */
  phaseEndsAt?: number;
  /** Agent select: how many enemies have locked (Riot hides which agents). */
  enemyLockCount?: number;
  enemyTeamSize?: number;
};

export type LiveTeamSummary = {
  id: string;
  averageTier: number | null;
  ratedPlayers: number;
};

export type PlayerStreak = {
  kind: "win" | "lose" | null;
  matches: number;
  rr: number;
};

export type RecentPlayerStats = {
  matches: number;
  kills: number;
  deaths: number;
  assists: number;
  wins: number;
  kd: number;
  winRate: number;
  acs: number;
  dpr: number;
  rankShields: 0 | 1 | 2 | null;
  history: RecentMatchSummary[];
  streak?: PlayerStreak;
};

export type RecentMatchSummary = {
  matchId: string;
  startMillis: number;
  mapId: string;
  agentId: string;
  won: boolean;
  allyRounds: number;
  enemyRounds: number;
  kills: number;
  deaths: number;
  assists: number;
  acs: number;
  dpr: number;
};

export type RecentStatsState =
  | { status: "loading" }
  | { status: "ready"; stats: RecentPlayerStats }
  | { status: "error"; error: string };

export type RecentStatsEvent =
  | {
      rosterKey: string;
      attemptId: number;
      puuid: string;
      success: true;
      stats: RecentPlayerStats;
      error: null;
    }
  | {
      rosterKey: string;
      attemptId: number;
      puuid: string;
      success: false;
      stats: null;
      error: string;
    };

export type LiveGameResponse =
  | {
      success: true;
      state: LiveState;
      rosterKey: string;
      match: LiveMatchContext | null;
      teams: LiveTeamSummary[];
      players: LivePlayer[];
      events?: LiveGameEvent[];
      warning?: "rateLimited" | "unavailable" | null;
      /** Seconds until throttled requests are worth trying again. */
      retryInSeconds?: number | null;
    }
  | { success: false; code: "loginRequired" }
  | { success: false; error: string };
