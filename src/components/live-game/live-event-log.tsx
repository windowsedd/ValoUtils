import type { LiveGameEvent, LivePlayer } from "@/types/live-game";
import { localize, type AgentAsset } from "@/util/valorant-assets";
import { LuLockKeyhole } from "react-icons/lu";
import { useTranslation } from "react-i18next";
import { selfTeamId } from "./live-party-order";

type Props = {
  events: readonly LiveGameEvent[];
  players: readonly LivePlayer[];
  agents: Map<string, AgentAsset>;
};

/** Your team's locks: pregame's Ally players, or your Red/Blue team in coregame. */
const alliedPlayers = (players: readonly LivePlayer[]) => {
  const selfTeam = selfTeamId(players);
  return new Map(players
    .filter((player) => player.isSelf || player.teamId === "Ally" ||
      ((selfTeam === "Red" || selfTeam === "Blue") && player.teamId === selfTeam))
    .map((player) => [player.puuid.toLowerCase(), player]));
};

/** The lock events the Lock order tab lists (and counts in its tab). */
export const alliedLockEvents = (events: readonly LiveGameEvent[], players: readonly LivePlayer[]) => {
  const allies = alliedPlayers(players);
  return events.filter((event) => allies.has(event.playerId.toLowerCase()));
};

/**
 * Allied agent locks for the current match: Live Game's Lock order tab.
 * The tab itself carries the count, so the panel is just the list.
 */
export const LiveEventLog = ({ events, players, agents }: Props) => {
  const { t, i18n } = useTranslation();
  const allies = alliedPlayers(players);
  const alliedEvents = alliedLockEvents(events, players);

  return (
    <section
      className="mx-auto flex w-full max-w-2xl flex-col overflow-hidden rounded-[10px] border border-(--line) bg-(--surface)"
      aria-label={t("liveGame.lockOrder")}
      data-live-events=""
    >
      <div className="flex flex-col">
        {alliedEvents.length === 0 ? (
          <div className="flex flex-col items-center justify-center gap-2 px-6 py-14 text-center">
            <LuLockKeyhole aria-hidden="true" className="text-xl text-(--text-muted) opacity-60" />
            <p className="text-xs text-(--text-muted)">{t("liveGame.eventLogEmpty")}</p>
          </div>
        ) : (
          <ol role="log" aria-label={t("liveGame.eventLog")} aria-live="polite" aria-relevant="additions" className="flex flex-col p-2">
            {/* Lock order: first lock at the top, as agent select played out. */}
            {[...alliedEvents].sort((a, b) => a.observedAt - b.observedAt).map((event, index) => {
              const player = allies.get(event.playerId.toLowerCase());
              const nameVisible = player && (!player.incognito || player.inMyParty || player.isSelf);
              const name = nameVisible && player.gameName
                ? `${player.gameName}${player.tagLine ? `#${player.tagLine}` : ""}`
                : t("liveGame.hidden");
              const asset = agents.get(event.agentId.toLowerCase());
              const agent = localize(asset?.name) || t("liveGame.hiddenAgent");
              const observed = new Date(event.observedAt);
              // Timed from the start of agent select when ValoUtils saw it
              // begin; otherwise the clock time it was first seen.
              const timed = typeof event.afterMs === "number";
              return (
                <li key={event.id} data-lock-fast={event.fast ? "true" : undefined} className="flex items-center gap-3 rounded-[8px] px-2.5 py-2 hover:bg-(--surface-hover)">
                  <span className="w-5 shrink-0 text-right font-mono text-[11px] text-(--text-muted)">{index + 1}</span>
                  <span className="grid h-9 w-9 shrink-0 place-items-center overflow-hidden rounded-[8px] bg-(--control)">
                    {asset?.icon
                      ? <img src={asset.icon} alt="" className="h-full w-full object-cover" />
                      : <LuLockKeyhole aria-hidden="true" className="text-xs text-(--accent-selected)" />}
                  </span>
                  <p className="min-w-0 flex-1 break-words text-[13px] leading-snug text-(--text-secondary)">
                    {t("liveGame.agentLocked", { player: name, agent })}
                    {event.fast && <span className="ml-1 text-[10px] font-semibold text-amber-200">⚡ {t("liveGame.lockFastShort")}</span>}
                  </p>
                  <time
                    dateTime={observed.toISOString()}
                    title={timed ? observed.toLocaleString(i18n.language) : `${observed.toLocaleString(i18n.language)} · ${t("liveGame.lockUntimedHint")}`}
                    className={`shrink-0 text-[10px] [font-variant-numeric:tabular-nums] ${event.fast ? "font-semibold text-amber-200" : timed ? "font-semibold text-(--text-secondary)" : "font-mono text-(--text-muted)"}`}
                  >
                    {timed
                      ? `+${Math.round((event.afterMs ?? 0) / 1000)}s`
                      : observed.toLocaleTimeString(i18n.language, { hour: "2-digit", minute: "2-digit", second: "2-digit", hour12: false })}
                  </time>
                </li>
              );
            })}
          </ol>
        )}
        <p className="border-t border-(--line) px-4 py-2.5 text-[11px] leading-4 text-(--text-muted)">{t("liveGame.lockOrderHint")}</p>
      </div>
    </section>
  );
};
