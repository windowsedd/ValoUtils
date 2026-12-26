import type { FriendMatch } from "@/types/friend-profile";
import type { MatchDetails } from "@/types/matches";

/** A day runs to 05:00, so a late session isn't cut in two at midnight. */
export const DAY_STARTS_AT = 5;
/** Matches `career_get` asks for (`career_match_history_indices`). */
const HISTORY_SIZE = 25;

export const dayStart = (now: number): number => {
  const start = new Date(now);
  if (start.getHours() < DAY_STARTS_AT) start.setDate(start.getDate() - 1);
  return start.setHours(DAY_STARTS_AT, 0, 0, 0);
};

/** `none` is a mode without two teams (Deathmatch); null means the match hasn't loaded. */
export type Outcome = "win" | "loss" | "draw" | "none" | null;

const lineOf = (details: MatchDetails | undefined, puuid: string) =>
  details?.players.find((player) => player.subject.toLowerCase() === puuid.toLowerCase());

export const matchOutcome = (details: MatchDetails | undefined, puuid: string): Outcome => {
  if (!details) return null;
  const teamId = lineOf(details, puuid)?.teamId;
  const own = details.teams.find((team) => team.teamId === teamId);
  if (!own || details.teams.length !== 2) return "none";
  if (own.won) return "win";
  return details.teams.some((team) => team.won) ? "loss" : "draw";
};

export type TodaySummary = {
  /** Oldest first, as they were played. */
  matches: { match: FriendMatch; outcome: Outcome }[];
  wins: number;
  losses: number;
  draws: number;
  /** Net RR; null with no Competitive match Riot has posted RR for. */
  rr: number | null;
  /** Null until a match has loaded. */
  kd: number | null;
  /** Every match Riot returned is from today, so there may be more. */
  more: boolean;
};

export const summarizeToday = (
  history: readonly FriendMatch[],
  details: Readonly<Record<string, MatchDetails | undefined>>,
  puuid: string,
  now: number,
): TodaySummary => {
  const start = dayStart(now);
  const matches = history
    .filter((match) => match.startMillis >= start)
    .sort((a, b) => a.startMillis - b.startMillis)
    .map((match) => ({ match, outcome: matchOutcome(details[match.matchId], puuid) }));
  const count = (outcome: Outcome) => matches.filter((entry) => entry.outcome === outcome).length;
  const earned = matches.flatMap(({ match }) => (match.rrEarned === null ? [] : [match.rrEarned]));
  const lines = matches.flatMap(({ match }) => lineOf(details[match.matchId], puuid) ?? []);
  const sum = (field: "kills" | "deaths") => lines.reduce((total, line) => total + line[field], 0);
  return {
    matches,
    wins: count("win"),
    losses: count("loss"),
    draws: count("draw"),
    rr: earned.length ? earned.reduce((total, rr) => total + rr, 0) : null,
    kd: lines.length ? sum("kills") / Math.max(1, sum("deaths")) : null,
    more: matches.length >= HISTORY_SIZE,
  };
};
