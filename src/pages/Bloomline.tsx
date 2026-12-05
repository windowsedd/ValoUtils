import { invoke } from "@tauri-apps/api/core";
import { useEffect, useMemo, useState } from "react";
import { useTranslation } from "react-i18next";
import {
  LuCheck,
  LuCircleCheck,
  LuClock,
  LuFlower2,
  LuFrame,
  LuHash,
  LuHistory,
  LuIdCard,
  LuImage,
  LuLock,
  LuMessageSquareQuote,
  LuPaintbrush,
  LuPalette,
  LuRefreshCw,
  LuSearch,
  LuSquarePlay,
  LuTag,
  LuUser,
} from "react-icons/lu";
import CustomButton from "@/components/button";
import { LoginRequiredPanel } from "@/components/login-required-panel";
import { PageHeader, SectionCard, pageBodyClass } from "@/components/section-card";
import { agentGradientColor } from "@/pages/battlepass/battlepass-state";
import { reportIpcError } from "@/util/ipc";
import { rateLimitedSeconds } from "@/util/rate-limit";
import { useAgentAssets } from "@/util/use-agent-assets";
import {
  getSeasonAssets,
  localize,
  type AgentAsset,
  type SeasonAsset,
} from "@/util/valorant-assets";
import {
  acceptedBloomlineDetail,
  actLevelProgress,
  activeActEndMillis,
  bloomlineAgentRows,
  formatActCountdown,
  masteryRewardTrack,
  portraitUpgrades,
  selectedBloomlineAgent,
  type BloomlineAgent,
  type BloomlineResponse,
  type MasteryRewardIcon,
  type PortraitUpgradeTier,
} from "./bloomline/bloomline-state";

const track = (event: string) => invoke("analytics_track", { args: [event] }).catch(reportIpcError);
const amount = (value: number | null | undefined) =>
  value === null || value === undefined ? "—" : value.toLocaleString();
const padLevel = (value: number | null | undefined) =>
  value === null || value === undefined ? "—" : String(value).padStart(2, "0");

const MILESTONE_INDEX = new Set([0, 3, 6, 9]);

const portraitTierBackdrop = (
  level: PortraitUpgradeTier["level"],
  grad0: string,
  grad1: string,
  gradAccent: string,
): { background: string; borderColor: string; boxShadow?: string; ribbonBg: string } => {
  switch (level) {
    case 1:
      return {
        background: "#1b1c22",
        borderColor: "rgba(161,161,170,0.55)",
        ribbonBg: "#a8aeb8",
      };
    case 4:
      return {
        background: `linear-gradient(180deg, #1b1c22 55%, ${grad1} 100%)`,
        borderColor: gradAccent,
        ribbonBg: gradAccent,
      };
    case 7:
      return {
        background: `linear-gradient(150deg, ${gradAccent} 0%, ${grad0} 100%)`,
        borderColor: gradAccent,
        boxShadow: `0 0 14px ${grad0}`,
        ribbonBg: `color-mix(in srgb, ${gradAccent} 35%, #ffffff)`,
      };
    case 10:
      return {
        background: `linear-gradient(150deg, ${grad0} 0%, ${gradAccent} 100%)`,
        borderColor: gradAccent,
        boxShadow: `0 0 18px ${grad0}`,
        ribbonBg: gradAccent,
      };
  }
};

const LaurelIcon = ({ flip = false }: { flip?: boolean }) => (
  <svg
    width="11"
    height="14"
    viewBox="0 0 12 16"
    fill="none"
    aria-hidden="true"
    className={flip ? "-scale-x-100" : undefined}
  >
    <path
      d="M9.5 14C5.2 12.8 3 9.7 3 6.2c0-1.9.8-3.6 2.1-4.8"
      stroke="currentColor"
      strokeWidth="1.25"
      strokeLinecap="round"
    />
    <path
      d="M5.2 4.2 2.4 3.4M4.1 6.7 1.4 6.5M4.4 9.5 1.9 10M5.9 11.8 4 13.2"
      stroke="currentColor"
      strokeWidth="1.25"
      strokeLinecap="round"
    />
  </svg>
);

const LaurelValue = ({ value }: { value: number | null | undefined }) => (
  <span className="inline-flex items-center gap-1 tabular-nums font-semibold">
    <LaurelIcon />
    <span>{amount(value)}</span>
    <LaurelIcon flip />
  </span>
);

const KingdomCreditGlyph = () => (
  <svg width="11" height="11" viewBox="0 0 12 12" fill="none" aria-hidden="true">
    <path
      d="M6 1L11 6L6 11L1 6L6 1Z"
      stroke="currentColor"
      strokeWidth="1.2"
      fill="currentColor"
      fillOpacity="0.18"
    />
    <path d="M6 3.2L8.8 6L6 8.8L3.2 6L6 3.2Z" fill="currentColor" />
  </svg>
);

const RewardGlyph = ({ icon }: { icon: MasteryRewardIcon }) => {
  switch (icon) {
    case "spray":
      return <LuPaintbrush className="size-[18px]" aria-hidden="true" />;
    case "title":
      return (
        <span className="text-[14px] font-bold leading-none tracking-tight" aria-hidden="true">
          Aa
        </span>
      );
    case "card":
      return <LuIdCard className="size-[18px]" aria-hidden="true" />;
    case "stat":
      return <LuHash className="size-[17px]" aria-hidden="true" />;
    case "quote":
      return <LuMessageSquareQuote className="size-[18px]" aria-hidden="true" />;
    case "frame":
      return <LuFrame className="size-[18px]" aria-hidden="true" />;
    case "background":
      return <LuImage className="size-[18px]" aria-hidden="true" />;
    case "skin":
      return <LuPalette className="size-[18px]" aria-hidden="true" />;
    case "buddy":
      return <LuTag className="size-[17px]" aria-hidden="true" />;
    case "pose":
      return <LuUser className="size-[18px]" aria-hidden="true" />;
    case "animatedCard":
      return <LuSquarePlay className="size-[18px]" aria-hidden="true" />;
  }
};

const useNowTicker = (enabled: boolean) => {
  const [now, setNow] = useState(() => Date.now());
  useEffect(() => {
    if (!enabled) return;
    setNow(Date.now());
    const id = window.setInterval(() => setNow(Date.now()), 1_000);
    return () => window.clearInterval(id);
  }, [enabled]);
  return now;
};

export const BloomlineContent = ({
  agents,
  assets,
  selectedId,
  onSelect,
  detail,
  detailLoading,
  detailError,
  onRetry,
  actEndMillis = null,
  nowMillis,
}: {
  agents: BloomlineAgent[];
  assets: Map<string, AgentAsset>;
  selectedId: string | null;
  onSelect: (id: string) => void;
  detail: BloomlineAgent | null;
  detailLoading: boolean;
  detailError: string | null;
  onRetry: () => void;
  actEndMillis?: number | null;
  nowMillis?: number;
}) => {
  const { t } = useTranslation();
  const [query, setQuery] = useState("");
  const tickedNow = useNowTicker(actEndMillis !== null && nowMillis === undefined);
  const now = nowMillis ?? tickedNow;

  const names = new Map([...assets].map(([id, asset]) => [id, localize(asset.name)]));
  const rows = bloomlineAgentRows(agents, names, query);
  const selected = agents.find((agent) => agent.agentId === selectedId);
  const name = (id: string) =>
    names.get(id) || `${t("bloomline.unknownAgent")} · ${id.slice(0, 8)}`;
  const shown = detail ?? selected;
  const asset = selectedId ? assets.get(selectedId) : undefined;
  const roleName = asset?.role ? localize(asset.role.name) : "";
  const progress = actLevelProgress(shown?.level ?? null, shown?.points ?? null);
  const upgrades = portraitUpgrades(shown?.level ?? null, shown?.previousLevel ?? null);
  const rewardStages = masteryRewardTrack(shown?.longLevel ?? null);
  const countdown = formatActCountdown(actEndMillis, now);

  const grad0 = agentGradientColor(asset?.gradient?.[0], "#4b1d80");
  const grad1 = agentGradientColor(asset?.gradient?.[1], "#14141d");
  const gradAccent = agentGradientColor(asset?.gradient?.[2], "#c347c7");

  return (
    <div className="grid min-h-0 gap-4 @3xl:grid-cols-[minmax(16.5rem,20rem)_minmax(0,1fr)]">
      <SectionCard title={t("bloomline.agents")} count={agents.length}>
        <label className="mx-1 mb-3 flex items-center gap-2 rounded-[8px] border border-(--border) bg-(--control) px-3 py-2 focus-within:border-(--accent)">
          <LuSearch aria-hidden="true" className="shrink-0 text-(--text-secondary)" />
          <input
            value={query}
            onChange={(event) => setQuery(event.target.value)}
            aria-label={t("bloomline.search")}
            placeholder={t("bloomline.search")}
            className="min-w-0 flex-1 bg-transparent text-[13px] text-(--text-primary) outline-none placeholder:text-(--text-secondary)"
          />
        </label>
        <div className="grid grid-cols-[minmax(0,1fr)_3.5rem_4.5rem] gap-2 px-3 pb-2 text-[11px] text-(--text-secondary)">
          <span>{t("bloomline.agent")}</span>
          <span className="text-right">{t("bloomline.level")}</span>
          <span className="text-right">{t("bloomline.points")}</span>
        </div>
        <div className="max-h-[42rem] overflow-y-auto">
          {rows.map((agent) => (
            <button
              key={agent.agentId}
              type="button"
              onClick={() => onSelect(agent.agentId)}
              aria-pressed={selectedId === agent.agentId}
              className={`grid w-full grid-cols-[minmax(0,1fr)_3.5rem_4.5rem] items-center gap-2 rounded-[8px] px-3 py-2.5 text-left text-[13px] outline-none transition-colors focus-visible:ring-2 focus-visible:ring-(--accent) motion-reduce:transition-none ${selectedId === agent.agentId ? "bg-(--accent-soft) text-(--accent-selected)" : "text-(--text-primary) hover:bg-(--surface-hover)"}`}
            >
              <span className="flex min-w-0 items-center gap-2.5">
                {assets.get(agent.agentId)?.icon ? (
                  <img
                    src={assets.get(agent.agentId)!.icon}
                    alt=""
                    className="size-9 shrink-0 rounded-[6px] object-contain"
                  />
                ) : (
                  <LuFlower2
                    aria-hidden="true"
                    className="size-9 shrink-0 p-1.5 text-(--text-secondary)"
                  />
                )}
                <span className="min-w-0">
                  <span className="block truncate font-medium" title={agent.agentId}>
                    {name(agent.agentId)}
                  </span>
                  {agent.longLevel !== null && (
                    <span className="block text-[11px] text-(--text-muted) tabular-nums">
                      {t("bloomline.lifetimeShort", { level: agent.longLevel })}
                    </span>
                  )}
                </span>
              </span>
              <span className="text-right tabular-nums">{amount(agent.level)}</span>
              <span className="text-right tabular-nums">{amount(agent.points)}</span>
            </button>
          ))}
          {rows.length === 0 && (
            <p className="px-3 py-6 text-[13px] text-(--text-secondary)">
              {t("bloomline.noResults")}
            </p>
          )}
        </div>
      </SectionCard>

      <div className="flex min-w-0 flex-col gap-4">
        {/* Agent Hero Banner */}
        <section
          data-bloomline-hero=""
          aria-label={selectedId ? name(selectedId) : t("bloomline.progression")}
          className="relative min-h-[156px] overflow-hidden rounded-[12px] border border-(--border)"
          style={{
            background: `linear-gradient(125deg, ${grad0} 0%, ${grad1} 68%, ${grad0} 100%)`,
          }}
        >
          <div
            aria-hidden="true"
            className="pointer-events-none absolute inset-x-0 bottom-0 h-[3px]"
            style={{ background: gradAccent }}
          />
          <div
            aria-hidden="true"
            className="pointer-events-none absolute inset-y-0 right-0 w-[min(52%,20rem)] [mask-image:linear-gradient(to_right,transparent,black_24%)]"
          >
            {asset?.background && (
              <img
                src={asset.background}
                alt=""
                className="absolute right-4 top-1/2 h-[145%] max-w-none -translate-y-1/2 opacity-20 mix-blend-screen"
              />
            )}
            {asset?.portrait && (
              <img
                src={asset.portrait}
                alt=""
                className="absolute left-1/2 top-[-10%] h-[210%] max-w-none -translate-x-1/2 drop-shadow-[0_10px_22px_rgba(0,0,0,0.5)]"
              />
            )}
          </div>
          <div className="relative flex flex-col items-start gap-1.5 px-5 py-4 pr-28">
            <span
              data-bloomline-lifetime=""
              title={t("bloomline.lifetimeLevel")}
              className="inline-flex items-center rounded-full bg-black/35 px-2.5 py-0.5 text-[12px] text-white/95 backdrop-blur-xs"
            >
              <LaurelValue value={shown?.longLevel ?? null} />
            </span>
            <h2 className="mt-1 text-[26px] font-extrabold uppercase leading-tight tracking-wide text-white drop-shadow-[0_2px_8px_rgba(0,0,0,0.35)]">
              {selectedId ? name(selectedId) : t("bloomline.progression")}
            </h2>
            <p className="text-[13px] font-bold uppercase tracking-wider text-white/90 tabular-nums">
              {t("bloomline.actLevelLabel", { level: amount(shown?.level ?? null) })}
            </p>
            {roleName && (
              <p className="text-[12px] font-medium text-white/75">{roleName}</p>
            )}
          </div>
          <div
            aria-hidden="true"
            className="absolute bottom-0 right-0 flex h-8 min-w-[3.4rem] items-center justify-end pl-5 pr-3 text-[14px] font-extrabold tabular-nums text-slate-950"
            style={{
              background: gradAccent,
              clipPath: "polygon(28% 0, 100% 0, 100% 100%, 0 100%)",
            }}
          >
            {padLevel(shown?.level ?? null)}
          </div>
        </section>

        {/* Act Levels Card */}
        <section
          data-bloomline-act-levels=""
          className="rounded-[12px] border border-(--border) bg-(--surface) p-4 sm:p-5"
        >
          <div className="flex items-center justify-between gap-3">
            <h3 className="text-[14px] font-semibold text-(--text-primary)">
              {t("bloomline.actLevels")}
            </h3>
            {countdown && (
              <span
                data-bloomline-countdown=""
                className="inline-flex items-center gap-1.5 text-[12px] tabular-nums text-(--text-secondary)"
              >
                <span>{countdown}</span>
                <LuClock aria-hidden="true" className="size-3.5 text-(--text-muted)" />
              </span>
            )}
          </div>

          <div className="mt-3 flex flex-wrap items-baseline justify-between gap-2">
            <span className="text-[20px] font-bold text-(--text-primary) tabular-nums">
              {t("bloomline.actLevelLabel", { level: amount(shown?.level ?? null) })}
            </span>
            <span
              data-bloomline-mp=""
              className="text-[14px] font-semibold tabular-nums text-[#ff4655]"
            >
              {progress.maxed
                ? t("bloomline.maxActLevel")
                : progress.nextLevelTarget !== null
                  ? t("bloomline.mpProgress", {
                      current: amount(progress.points),
                      target: progress.nextLevelTarget.toLocaleString(),
                    })
                  : progress.points !== null
                    ? t("bloomline.mpAmount", { amount: progress.points.toLocaleString() })
                    : "—"}
            </span>
          </div>

          {/* 10-segment progress bar with milestone diamonds at Act Levels 1, 4, 7, 10 */}
          <div
            className="mt-3 grid grid-cols-10 gap-1.5"
            role="progressbar"
            aria-label={t("bloomline.actLevels")}
            aria-valuemin={0}
            aria-valuemax={10}
            aria-valuenow={progress.level ?? 0}
          >
            {progress.segments.map((fill, index) => {
              const milestone = index + 1;
              const isMilestone = MILESTONE_INDEX.has(index);
              const reached = progress.level !== null && progress.level >= milestone;
              return (
                <div key={milestone} className="flex flex-col items-end">
                  <div className="h-2 w-full overflow-hidden rounded-full bg-(--control)">
                    <div
                      className="h-full rounded-full bg-[#ff4655] transition-[width] duration-300 motion-reduce:transition-none"
                      style={{ width: `${Math.round(fill * 100)}%` }}
                    />
                  </div>
                  <div className="mt-1.5 flex h-2.5 w-full items-center justify-end pr-0.5">
                    {isMilestone && (
                      <span
                        data-milestone={milestone}
                        data-reached={String(reached)}
                        className={`block size-2 rotate-45 ${
                          reached
                            ? "bg-[#ff4655]"
                            : "border border-(--text-muted) bg-transparent"
                        }`}
                      />
                    )}
                  </div>
                </div>
              );
            })}
          </div>

          {/* 4 Portrait Upgrade milestone cards */}
          <div className="mt-4 grid grid-cols-2 gap-3 sm:grid-cols-4">
            {upgrades.map((tier) => {
              const visual = portraitTierBackdrop(tier.level, grad0, grad1, gradAccent);
              const locked = tier.status === "locked";
              const statusLabel =
                tier.status === "unlocked"
                  ? t("bloomline.upgradeUnlocked")
                  : tier.status === "carried"
                    ? t("bloomline.upgradeCarried")
                    : t("bloomline.upgradeLocked");
              return (
                <div
                  key={tier.level}
                  data-portrait-upgrade={tier.level}
                  data-status={tier.status}
                  className="flex flex-col items-center text-center"
                >
                  <div
                    className="relative aspect-square w-full overflow-hidden rounded-[10px] border-2"
                    style={{
                      background: visual.background,
                      borderColor: visual.borderColor,
                      boxShadow: visual.boxShadow,
                    }}
                  >
                    {tier.level === 10 && (
                      <div
                        aria-hidden="true"
                        data-tier-effect="10"
                        className="pointer-events-none absolute inset-0 overflow-hidden"
                      >
                        {asset?.background ? (
                          <img
                            src={asset.background}
                            alt=""
                            className="absolute left-1/2 top-1/2 h-[122%] w-[135%] max-w-none -translate-x-1/2 -translate-y-1/2 object-fill brightness-0 opacity-45"
                          />
                        ) : (
                          <div className="size-full bg-[radial-gradient(circle_at_50%_20%,transparent_20%,rgba(0,0,0,0.45)_100%)]" />
                        )}
                      </div>
                    )}
                    {asset?.icon ? (
                      <img
                        src={asset.icon}
                        alt=""
                        className="relative size-full object-cover"
                      />
                    ) : (
                      <div className="relative flex size-full items-center justify-center">
                        <LuFlower2
                          aria-hidden="true"
                          className="size-10 text-white/60"
                        />
                      </div>
                    )}
                    <span
                      aria-hidden="true"
                      className="absolute bottom-0 right-0 flex h-6 min-w-[2.2rem] items-center justify-end pl-3 pr-1.5 text-[11px] font-extrabold tabular-nums text-slate-950"
                      style={{
                        background: visual.ribbonBg,
                        clipPath: "polygon(30% 0, 100% 0, 100% 100%, 0 100%)",
                      }}
                    >
                      {padLevel(tier.level)}
                    </span>
                    {locked && (
                      <div
                        aria-hidden="true"
                        className="pointer-events-none absolute inset-0 bg-black/45"
                      />
                    )}
                    <span
                      title={statusLabel}
                      aria-label={statusLabel}
                      className={`absolute left-1.5 top-1.5 flex size-6 items-center justify-center rounded-full text-white shadow ${
                        locked ? "bg-zinc-600/95" : "bg-[#ff4655]"
                      }`}
                    >
                      {tier.status === "unlocked" ? (
                        <LuCheck className="size-3.5 stroke-[2.5]" aria-hidden="true" />
                      ) : tier.status === "carried" ? (
                        <LuHistory className="size-3.5 stroke-[2.2]" aria-hidden="true" />
                      ) : (
                        <LuLock className="size-3 stroke-[2.2]" aria-hidden="true" />
                      )}
                    </span>
                  </div>
                  <p className="mt-2 text-[12px] font-semibold text-(--text-primary)">
                    {t("bloomline.actLevelLabel", { level: tier.level })}
                  </p>
                  <p className="text-[11px] tabular-nums text-(--text-secondary)">
                    {t("bloomline.mpAmount", { amount: tier.cumulativeMp.toLocaleString() })}
                  </p>
                </div>
              );
            })}
          </div>

          <p className="mt-4 text-[12px] leading-5 text-(--text-secondary)">
            {t("bloomline.portraitUpgradeNote")}
          </p>

          <div className="mt-4 flex items-center justify-between gap-3 border-t border-(--line) pt-3.5">
            <span className="inline-flex items-center gap-2 text-[13px] font-medium text-(--text-primary)">
              <LuHistory aria-hidden="true" className="size-4 text-(--text-secondary)" />
              <span>{t("bloomline.lastActLevel")}</span>
            </span>
            <span
              data-bloomline-previous-level=""
              className="text-[14px] font-semibold tabular-nums text-(--text-primary)"
            >
              {amount(shown?.previousLevel ?? null)}
            </span>
          </div>

          <p className="mt-2 text-[12px] leading-5 text-(--text-muted)">
            {t("bloomline.actResetNote")}
          </p>
        </section>

        {/* Reward Track — Lifetime Level 5, 10, 15, 20, 25, 30 milestone cards */}
        <section data-bloomline-reward-track="" className="flex flex-col gap-3">
          <div className="flex items-end justify-between gap-3 px-0.5 pt-1">
            <h3 className="text-[18px] font-bold leading-tight text-(--text-primary)">
              {t("bloomline.rewardTrack")}
            </h3>
            <div className="text-right">
              <div className="text-[14px] text-(--text-primary)">
                <LaurelValue value={shown?.longLevel ?? null} />
              </div>
              <p className="text-[11px] text-(--text-muted)">{t("bloomline.lifetimeLevel")}</p>
            </div>
          </div>

          <div className="grid gap-3 @2xl:grid-cols-2">
            {rewardStages.map((stage) => (
              <div
                key={stage.level}
                data-reward-stage={stage.level}
                data-stage-reached={String(stage.reached)}
                className="rounded-[12px] border border-(--border) bg-(--surface) p-4"
              >
                <div className="flex items-center justify-between gap-2 pb-3">
                  <div className="flex items-center gap-2.5">
                    <span
                      className={`flex size-7 items-center justify-center rounded-full text-[12px] font-bold tabular-nums ${
                        stage.reached
                          ? "bg-[#ff4655]/25 text-white"
                          : "bg-(--control) text-(--text-primary)"
                      }`}
                    >
                      {stage.level}
                    </span>
                    <span className="text-[15px] font-bold text-(--text-primary)">
                      {t("bloomline.lifetimeLevelLabel", { level: stage.level })}
                    </span>
                  </div>
                  <span className="inline-flex items-center gap-1.5 text-[12px] text-(--text-muted)">
                    {stage.reached ? (
                      <>
                        <LuCircleCheck
                          aria-hidden="true"
                          className="size-3.5 text-(--text-secondary)"
                        />
                        <span>{t("bloomline.stageReached")}</span>
                      </>
                    ) : (
                      <>
                        <LuLock aria-hidden="true" className="size-3.5" />
                        <span>{t("bloomline.stageNotReached")}</span>
                      </>
                    )}
                  </span>
                </div>

                <ul className="flex flex-col gap-2.5">
                  {stage.items.map((item) => (
                    <li key={item.id} className="flex items-center gap-3">
                      <span
                        className={`flex size-10 shrink-0 items-center justify-center rounded-[10px] bg-(--control) ${
                          stage.reached ? "text-[#ff4655]" : "text-(--text-muted)"
                        }`}
                      >
                        <RewardGlyph icon={item.icon} />
                      </span>
                      <div className="min-w-0">
                        <p
                          className={`truncate text-[13px] font-semibold ${
                            stage.reached ? "text-(--text-primary)" : "text-(--text-muted)"
                          }`}
                        >
                          {t(`bloomline.${item.labelKey}`)}
                        </p>
                        <p
                          className={`mt-0.5 inline-flex items-center gap-1 text-[12px] tabular-nums ${
                            stage.reached ? "text-(--text-secondary)" : "text-(--text-muted)"
                          }`}
                        >
                          <KingdomCreditGlyph />
                          <span>{item.cost.toLocaleString()}</span>
                        </p>
                      </div>
                    </li>
                  ))}
                </ul>
              </div>
            ))}
          </div>

          <p className="px-0.5 text-[12px] leading-5 text-(--text-muted)">
            {t("bloomline.rewardTrackFooter")}
          </p>
        </section>

        {/* Equipped Stat Counters */}
        <SectionCard title={t("bloomline.stats")}>
          {detailLoading ? (
            <p role="status" className="px-3 py-5 text-[13px] text-(--text-secondary)">
              {t("bloomline.loadingStats")}
            </p>
          ) : detailError ? (
            <div role="alert" className="space-y-3 px-3 py-4">
              <p className="text-[13px] text-(--signal-neg)">{detailError}</p>
              <CustomButton color="secondary" onClick={onRetry}>
                {t("bloomline.retry")}
              </CustomButton>
            </div>
          ) : !detail?.stats?.length ? (
            <p className="px-3 py-5 text-[13px] text-(--text-secondary)">
              {t(detail?.stats === null ? "bloomline.statsUnavailable" : "bloomline.noStats")}
            </p>
          ) : (
            <>
              <p className="px-3 py-2 text-[12px] leading-5 text-(--text-secondary)">
                {t("bloomline.statsNote")}
              </p>
              <dl>
                {detail.stats.map((stat, index) => (
                  <div
                    key={`${stat.moduleId ?? stat.numberId}:${index}`}
                    className="flex items-center justify-between gap-3 border-t border-(--line) px-3 py-3"
                  >
                    <dt className="min-w-0">
                      <span className="text-[13px]">
                        {t("bloomline.statSlot", { number: index + 1 })}
                      </span>
                      <span
                        className="mt-1 block truncate font-mono text-[11px] text-(--text-secondary)"
                        title={stat.numberId}
                      >
                        {stat.numberId}
                      </span>
                    </dt>
                    <dd className="shrink-0 text-[14px] tabular-nums">{amount(stat.value)}</dd>
                  </div>
                ))}
              </dl>
            </>
          )}
        </SectionCard>
      </div>
    </div>
  );
};

const Bloomline = () => {
  const { t, i18n } = useTranslation();
  const [reply, setReply] = useState<BloomlineResponse | null>(null);
  const [selected, setSelected] = useState<string | null>(null);
  const [reload, setReload] = useState(0);
  const [seasons, setSeasons] = useState<Map<string, SeasonAsset>>(new Map());
  const [detailState, setDetailState] = useState<{
    owner: string;
    agentId: string;
    reply: BloomlineResponse;
  } | null>(null);
  const agents = useMemo(() => (reply?.success ? (reply.agents ?? []) : []), [reply]);
  const assets = useAgentAssets(agents.map((agent) => agent.agentId));
  const owner = reply?.success ? (reply.puuid ?? null) : null;
  const selectedId = selectedBloomlineAgent(agents, selected);
  const loading = reply === null;
  const refresh = () => {
    setReload((value) => value + 1);
    void track("bloomline:refresh");
  };

  useEffect(() => {
    void track("bloomline:view");
  }, []);

  useEffect(() => {
    let active = true;
    getSeasonAssets().then((seasonMap) => {
      if (active) setSeasons(seasonMap);
    });
    return () => {
      active = false;
    };
  }, []);

  const actEndMillis = useMemo(() => activeActEndMillis(seasons, Date.now()), [seasons]);

  useEffect(() => {
    let active = true;
    setReply(null);
    setDetailState(null);
    invoke<BloomlineResponse>("bloomline_get", { args: [] })
      .then((value) => {
        if (active) setReply(value);
      })
      .catch((error) => {
        if (active) setReply({ success: false, error: String(error) });
      });
    return () => {
      active = false;
    };
  }, [reload]);

  useEffect(() => {
    if (!owner || !selectedId) return;
    let active = true;
    setDetailState(null);
    const apply = (value: BloomlineResponse) => {
      if (!active) return;
      if (value.code === "accountChanged" || value.code === "loginRequired") {
        setReply(value);
        setDetailState(null);
      } else {
        setDetailState({ owner, agentId: selectedId, reply: value });
      }
    };
    invoke<BloomlineResponse>("bloomline_get", { args: [selectedId, owner] })
      .then(apply)
      .catch((error) => apply({ success: false, error: String(error) }));
    return () => {
      active = false;
    };
  }, [owner, selectedId]);

  const errorText = (response: BloomlineResponse) => {
    const seconds = rateLimitedSeconds(response);
    if (seconds !== null) return t("common.rateLimited", { seconds });
    if (response.code === "accountChanged") return t("bloomline.accountChanged");
    return response.error || t("bloomline.failedToLoad");
  };
  const detailReply =
    detailState?.owner === owner && detailState.agentId === selectedId ? detailState.reply : null;
  const detail =
    owner && selectedId && detailReply
      ? acceptedBloomlineDetail(detailReply, owner, selectedId)
      : null;
  const detailError = detailReply && !detail ? errorText(detailReply) : null;

  return (
    <div className="@container flex h-full min-h-0 flex-col">
      <PageHeader
        icon={<LuFlower2 />}
        title={t("bloomline.title")}
        subtitle={t("bloomline.subtitle")}
      >
        <CustomButton color="secondary" isDisabled={loading} onClick={refresh}>
          <LuRefreshCw aria-hidden="true" />
          {t("bloomline.refresh")}
        </CustomButton>
      </PageHeader>
      <div className={pageBodyClass} lang={i18n.language}>
        {loading ? (
          <p role="status" className="py-8 text-[13px] text-(--text-secondary)">
            {t("bloomline.loading")}
          </p>
        ) : reply.code === "loginRequired" ? (
          <LoginRequiredPanel
            title={t("bloomline.loginRequired")}
            description={t("bloomline.loginDescription")}
            onRetry={refresh}
          />
        ) : !reply.success ? (
          <div role="alert" className="py-5">
            <p className="text-[13px] text-(--signal-neg)">{errorText(reply)}</p>
            <p className="mt-2 text-[12px] text-(--text-secondary)">{t("bloomline.retryHint")}</p>
          </div>
        ) : agents.length === 0 ? (
          <div className="py-8">
            <p className="text-[14px] font-medium">{t("bloomline.empty")}</p>
            <p className="mt-2 text-[13px] text-(--text-secondary)">
              {t("bloomline.emptyDescription")}
            </p>
          </div>
        ) : (
          <BloomlineContent
            agents={agents}
            assets={assets}
            selectedId={selectedId}
            onSelect={(id) => {
              setSelected(id);
              void track("bloomline:select");
            }}
            detail={detail}
            detailLoading={!detailReply}
            detailError={detailError}
            onRetry={refresh}
            actEndMillis={actEndMillis}
          />
        )}
      </div>
    </div>
  );
};

export default Bloomline;
