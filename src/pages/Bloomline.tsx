import { invoke } from "@tauri-apps/api/core";
import { useEffect, useMemo, useState, type ReactNode } from "react";
import { useTranslation } from "react-i18next";
import {
  LuCheck,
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
import { PageHeader, pageBodyClass } from "@/components/section-card";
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
  agentAccent,
  bloomlineAgentRows,
  defaultRewardStage,
  rewardLineFill,
  sortBloomlineRows,
  formatActCountdown,
  masteryRewardTrack,
  portraitUpgrades,
  selectedBloomlineAgent,
  type BloomlineAgent,
  type BloomlineResponse,
  type BloomlineSort,
  type MasteryRewardIcon,
  type PortraitUpgradeTier,
} from "./bloomline/bloomline-state";

const track = (event: string) => invoke("analytics_track", { args: [event] }).catch(reportIpcError);
const amount = (value: number | null | undefined) =>
  value === null || value === undefined ? "—" : value.toLocaleString();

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

/** Agent row's 10-step Act bar in the list. */
const MiniActBar = ({ agent, color }: { agent: BloomlineAgent; color: string }) => {
  const segments = actLevelProgress(agent.level, agent.points).segments;
  return (
    <span aria-hidden="true" className="mt-1 grid grid-cols-10 gap-[2px]">
      {segments.map((fill, index) => (
        <span
          key={index}
          className="h-[3px] rounded-full"
          style={{
            background: `linear-gradient(90deg, ${color} ${Math.round(fill * 100)}%, var(--control) 0)`,
          }}
        />
      ))}
    </span>
  );
};

const SORTS: readonly BloomlineSort[] = ["lifetime", "act", "name"];

const cardClass = "rounded-[12px] border border-(--border) bg-(--surface)";

/** Card header: title, then a quiet note on the right. */
const CardHeader = ({ title, note, noteTitle }: { title: string; note?: ReactNode; noteTitle?: string }) => (
  <header className="flex items-center justify-between gap-3 border-b border-(--line) px-4 py-2.5">
    <h3 className="text-[13px] font-semibold text-(--text-primary)">{title}</h3>
    {note && (
      <span className="min-w-0 truncate text-[11px] text-(--text-muted)" title={noteTitle}>
        {note}
      </span>
    )}
  </header>
);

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
  const [sort, setSort] = useState<BloomlineSort>("lifetime");
  // The reward stage picked on the line, for the agent it was picked on.
  const [stagePick, setStagePick] = useState<{ agentId: string; level: number } | null>(null);
  const tickedNow = useNowTicker(actEndMillis !== null && nowMillis === undefined);
  const now = nowMillis ?? tickedNow;

  const names = new Map([...assets].map(([id, asset]) => [id, localize(asset.name)]));
  const rows = sortBloomlineRows(bloomlineAgentRows(agents, names, query), sort, names);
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
  const accent = agentAccent(asset?.gradient);
  // Text in the agent's colour, lifted so it reads on the dark page.
  const accentText = `color-mix(in srgb, ${accent} 70%, #ffffff)`;
  const accentFor = (id: string) => agentAccent(assets.get(id)?.gradient, "#8b8b95");

  const longLevel = shown?.longLevel ?? null;
  const pickedStage =
    stagePick && stagePick.agentId === selectedId ? stagePick.level : defaultRewardStage(rewardStages);
  const nextStage = rewardStages.find((stage) => !stage.reached);
  const lineFill = rewardLineFill(longLevel, rewardStages);

  const sortLabel: Record<BloomlineSort, string> = {
    lifetime: t("bloomline.sortLifetime", { defaultValue: "Lifetime" }),
    act: t("bloomline.sortAct", { defaultValue: "Act level" }),
    name: t("bloomline.sortName", { defaultValue: "Name" }),
  };
  const statusLabel = (status: PortraitUpgradeTier["status"]) =>
    status === "unlocked"
      ? t("bloomline.upgradeUnlocked")
      : status === "carried"
        ? t("bloomline.upgradeCarried")
        : t("bloomline.upgradeLocked");

  const agentIcon = (id: string, className: string) =>
    assets.get(id)?.icon ? (
      <img src={assets.get(id)!.icon} alt="" className={`${className} shrink-0 rounded-[6px] object-cover`} />
    ) : (
      <LuFlower2 aria-hidden="true" className={`${className} shrink-0 p-1.5 text-(--text-secondary)`} />
    );

  return (
    <div className="@container flex min-h-0 flex-1 flex-col">
      <div className="flex min-h-0 flex-1 flex-col @3xl:flex-row">
        {/* Wide windows: the agent list stays put with its own scroll. */}
        <aside
          aria-label={t("bloomline.agents")}
          className="hidden w-[17.5rem] shrink-0 flex-col border-r border-(--line) @3xl:flex"
        >
          <div className="flex shrink-0 flex-col gap-2 px-3 pb-2 pt-4">
            <label className="flex h-8 items-center gap-2 rounded-[8px] border border-(--border) bg-(--control) px-2.5 focus-within:border-(--accent)">
              <LuSearch aria-hidden="true" className="shrink-0 text-(--text-muted)" />
              <input
                value={query}
                onChange={(event) => setQuery(event.target.value)}
                aria-label={t("bloomline.search")}
                placeholder={t("bloomline.search")}
                className="min-w-0 flex-1 bg-transparent text-[12px] text-(--text-primary) outline-none placeholder:text-(--text-muted)"
              />
            </label>
            <div
              role="radiogroup"
              aria-label={t("bloomline.sortLabel", { defaultValue: "Sort agents" })}
              className="grid grid-cols-3 gap-0.5 rounded-[8px] border border-(--border) bg-(--control) p-0.5"
            >
              {SORTS.map((id) => (
                <button
                  key={id}
                  type="button"
                  role="radio"
                  aria-checked={sort === id}
                  onClick={() => setSort(id)}
                  className={`h-6 rounded-[6px] text-[11px] font-medium outline-none transition-colors focus-visible:shadow-[0_0_0_2px_var(--accent-soft)] ${
                    sort === id
                      ? "bg-(--surface) text-(--text-primary) shadow-[0_1px_2px_rgba(0,0,0,0.3)]"
                      : "text-(--text-muted) hover:text-(--text-secondary)"
                  }`}
                >
                  {sortLabel[id]}
                </button>
              ))}
            </div>
          </div>
          <div className="min-h-0 flex-1 overflow-y-auto px-2 pb-3">
            {rows.map((agent) => {
              const isSelected = selectedId === agent.agentId;
              return (
                <button
                  key={agent.agentId}
                  type="button"
                  onClick={() => onSelect(agent.agentId)}
                  aria-pressed={isSelected}
                  className={`grid w-full grid-cols-[2.25rem_minmax(0,1fr)_auto] items-center gap-2.5 rounded-[8px] px-2 py-1.5 text-left outline-none transition-colors focus-visible:ring-2 focus-visible:ring-(--accent) motion-reduce:transition-none ${
                    isSelected ? "bg-(--accent-soft)" : "hover:bg-(--surface-hover)"
                  }`}
                >
                  {agentIcon(agent.agentId, "size-9")}
                  <span className="min-w-0">
                    <span
                      className={`block truncate text-[13px] font-medium ${isSelected ? "text-(--text-primary)" : "text-(--text-secondary)"}`}
                      title={agent.agentId}
                    >
                      {name(agent.agentId)}
                    </span>
                    <MiniActBar agent={agent} color={accentFor(agent.agentId)} />
                  </span>
                  <span className="flex flex-col items-end leading-tight" title={t("bloomline.lifetimeLevel")}>
                    <span className="text-[13px] font-semibold text-(--text-primary) [font-variant-numeric:tabular-nums]">
                      {amount(agent.longLevel)}
                    </span>
                    <span className="text-[10px] text-(--text-muted)">
                      {t("bloomline.actShort", { defaultValue: "Act" })}{" "}
                      <span className="[font-variant-numeric:tabular-nums]">{amount(agent.level)}</span>
                    </span>
                  </span>
                </button>
              );
            })}
            {rows.length === 0 && (
              <p className="px-3 py-6 text-[12px] text-(--text-secondary)">{t("bloomline.noResults")}</p>
            )}
          </div>
        </aside>

        {/* Narrow windows: a strip of agents above the detail. */}
        <nav
          aria-label={t("bloomline.agents")}
          className="flex shrink-0 gap-1.5 overflow-x-auto border-b border-(--line) px-4 py-2 @3xl:hidden"
        >
          {rows.map((agent) => {
            const isSelected = selectedId === agent.agentId;
            return (
              <button
                key={agent.agentId}
                type="button"
                onClick={() => onSelect(agent.agentId)}
                aria-pressed={isSelected}
                title={name(agent.agentId)}
                className={`flex shrink-0 flex-col items-center gap-0.5 rounded-[8px] border px-1.5 py-1 outline-none transition-colors focus-visible:ring-2 focus-visible:ring-(--accent) ${
                  isSelected ? "border-(--accent-border) bg-(--accent-soft)" : "border-transparent hover:bg-(--surface-hover)"
                }`}
              >
                {agentIcon(agent.agentId, "size-9")}
                <span className="text-[10px] text-(--text-secondary) [font-variant-numeric:tabular-nums]">
                  {amount(agent.longLevel)}
                </span>
              </button>
            );
          })}
        </nav>

        <div className="flex min-h-0 min-w-0 flex-1 flex-col gap-3.5 overflow-y-auto px-6 pb-6 pt-5">
          {/* Hero: the agent and this Act's progress in one banner. */}
          <section
            data-bloomline-hero=""
            aria-label={selectedId ? name(selectedId) : t("bloomline.progression")}
            className="relative shrink-0 overflow-hidden rounded-[12px] border border-(--border)"
            style={{ background: `linear-gradient(125deg, ${grad0} 0%, ${grad1} 70%)` }}
          >
            <div
              aria-hidden="true"
              className="pointer-events-none absolute inset-y-0 right-0 w-[min(46%,18rem)] [mask-image:linear-gradient(to_right,transparent,black_30%)]"
            >
              {asset?.background && (
                <img
                  src={asset.background}
                  alt=""
                  className="absolute right-4 top-1/2 h-[140%] max-w-none -translate-y-1/2 opacity-20 mix-blend-screen"
                />
              )}
              {asset?.portrait && (
                <img
                  src={asset.portrait}
                  alt=""
                  className="absolute left-1/2 top-[-8%] h-[190%] max-w-none -translate-x-1/2 drop-shadow-[0_10px_22px_rgba(0,0,0,0.5)]"
                />
              )}
            </div>
            <div className="relative flex flex-col gap-1 px-5 py-4 pr-[min(42%,15rem)]">
              <div className="flex flex-wrap items-center gap-2">
                <span
                  data-bloomline-lifetime=""
                  title={t("bloomline.lifetimeLevel")}
                  className="inline-flex items-center rounded-full bg-black/35 px-2.5 py-0.5 text-[12px] text-white/95"
                >
                  <LaurelValue value={shown?.longLevel ?? null} />
                </span>
                {roleName && <span className="text-[12px] font-medium text-white/75">{roleName}</span>}
              </div>
              <h2 className="truncate text-[26px] font-extrabold uppercase leading-tight tracking-wide text-white drop-shadow-[0_2px_8px_rgba(0,0,0,0.35)]">
                {selectedId ? name(selectedId) : t("bloomline.progression")}
              </h2>

              <div data-bloomline-act-levels="" className="mt-2 flex max-w-[30rem] flex-col gap-1.5">
                <div className="flex flex-wrap items-baseline justify-between gap-x-3 gap-y-0.5">
                  <span
                    className="text-[15px] font-bold text-white [font-variant-numeric:tabular-nums]"
                    title={t("bloomline.actLevels")}
                  >
                    {t("bloomline.actLevelLabel", { level: amount(shown?.level ?? null) })}
                  </span>
                  <span
                    data-bloomline-mp=""
                    className="text-[12px] font-semibold [font-variant-numeric:tabular-nums]"
                    style={{ color: accentText }}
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
                {/* 10 Act Levels, with diamonds at the Portrait Upgrades (1, 4, 7, 10). */}
                <div
                  className="grid grid-cols-10 gap-1"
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
                        <div className="h-1.5 w-full overflow-hidden rounded-full bg-white/15">
                          <div
                            className="h-full rounded-full transition-[width] duration-300 motion-reduce:transition-none"
                            style={{ width: `${Math.round(fill * 100)}%`, background: accent }}
                          />
                        </div>
                        <div className="mt-1 flex h-2 w-full items-center justify-end pr-0.5">
                          {isMilestone && (
                            <span
                              data-milestone={milestone}
                              data-reached={String(reached)}
                              className="block size-1.5 rotate-45 border"
                              style={
                                reached
                                  ? { background: accent, borderColor: accent }
                                  : { borderColor: "rgba(255,255,255,0.55)" }
                              }
                            />
                          )}
                        </div>
                      </div>
                    );
                  })}
                </div>
                <div className="flex flex-wrap items-center gap-x-4 gap-y-1 text-[11px] text-white/70">
                  {countdown && (
                    <span
                      data-bloomline-countdown=""
                      className="inline-flex items-center gap-1.5 [font-variant-numeric:tabular-nums]"
                      title={t("bloomline.actResetNote")}
                    >
                      <LuClock aria-hidden="true" className="size-3.5" />
                      <span>{countdown}</span>
                    </span>
                  )}
                  <span className="inline-flex items-center gap-1.5">
                    <LuHistory aria-hidden="true" className="size-3.5" />
                    <span>{t("bloomline.lastActLevel")}</span>
                    <span
                      data-bloomline-previous-level=""
                      className="font-semibold text-white [font-variant-numeric:tabular-nums]"
                    >
                      {amount(shown?.previousLevel ?? null)}
                    </span>
                  </span>
                </div>
              </div>
            </div>
          </section>

          {/* Portrait Upgrades: four compact rows instead of four large tiles. */}
          <section className={`${cardClass} shrink-0`}>
            <CardHeader
              title={t("bloomline.portraitUpgrades", { defaultValue: "Portrait upgrades" })}
              note={t("bloomline.portraitUpgradeLevels", { defaultValue: "Act Levels 1, 4, 7, 10" })}
              noteTitle={t("bloomline.portraitUpgradeNote")}
            />
            <div className="grid grid-cols-1 gap-2 p-2.5 @lg:grid-cols-2 @5xl:grid-cols-4">
              {upgrades.map((tier) => {
                const visual = portraitTierBackdrop(tier.level, grad0, grad1, accent);
                const locked = tier.status === "locked";
                return (
                  <div
                    key={tier.level}
                    data-portrait-upgrade={tier.level}
                    data-status={tier.status}
                    title={statusLabel(tier.status)}
                    className="grid grid-cols-[2.5rem_minmax(0,1fr)] items-center gap-2.5 rounded-[8px] bg-(--control)/60 px-2 py-1.5"
                  >
                    <span
                      className="relative size-10 overflow-hidden rounded-[7px] border-[1.5px]"
                      style={{
                        background: visual.background,
                        borderColor: locked ? "var(--border)" : visual.borderColor,
                      }}
                    >
                      {tier.level === 10 && (
                        <span
                          aria-hidden="true"
                          data-tier-effect="10"
                          className="pointer-events-none absolute inset-0 bg-[radial-gradient(circle_at_50%_20%,transparent_20%,rgba(0,0,0,0.45)_100%)]"
                        />
                      )}
                      {asset?.icon ? (
                        <img
                          src={asset.icon}
                          alt=""
                          className={`relative size-full object-cover ${locked ? "opacity-45 grayscale" : ""}`}
                        />
                      ) : (
                        <LuFlower2 aria-hidden="true" className="relative m-auto size-5 text-white/60" />
                      )}
                    </span>
                    <span className="min-w-0">
                      <span className="block truncate text-[12px] font-semibold text-(--text-primary)">
                        {t("bloomline.actLevelLabel", { level: tier.level })}
                      </span>
                      <span
                        className={`flex items-center gap-1 truncate text-[11px] ${
                          tier.status === "unlocked"
                            ? "text-(--signal-pos)"
                            : tier.status === "carried"
                              ? "text-(--signal-warn)"
                              : "text-(--text-muted)"
                        }`}
                      >
                        {tier.status === "unlocked" ? (
                          <LuCheck className="size-3 shrink-0" aria-hidden="true" />
                        ) : tier.status === "carried" ? (
                          <LuHistory className="size-3 shrink-0" aria-hidden="true" />
                        ) : (
                          <LuLock className="size-3 shrink-0" aria-hidden="true" />
                        )}
                        <span className="truncate [font-variant-numeric:tabular-nums]">
                          {tier.status === "unlocked"
                            ? t("bloomline.upgradeUnlockedShort", { defaultValue: "Unlocked" })
                            : tier.status === "carried"
                              ? t("bloomline.upgradeCarriedShort", { defaultValue: "From last Act" })
                              : t("bloomline.mpAmount", { amount: tier.cumulativeMp.toLocaleString() })}
                        </span>
                      </span>
                    </span>
                  </div>
                );
              })}
            </div>
          </section>

          {/* Lifetime reward track: one line, click a stage to see its rewards. */}
          <section data-bloomline-reward-track="" className={`${cardClass} shrink-0`}>
            <CardHeader
              title={t("bloomline.rewardTrack")}
              note={
                <>
                  {t("bloomline.lifetimeLevelLabel", { level: amount(longLevel) })}
                  {nextStage && longLevel !== null && (
                    <>
                      {" · "}
                      {t("bloomline.nextStageIn", {
                        defaultValue: "next stage in {{count}} levels",
                        count: nextStage.level - longLevel,
                      })}
                    </>
                  )}
                </>
              }
              noteTitle={t("bloomline.rewardTrackFooter")}
            />
            <div className="px-6 pb-1 pt-4">
              <div className="relative h-8">
                <span aria-hidden="true" className="absolute inset-x-3.5 top-[14px] h-1 rounded-full bg-(--control)" />
                <span
                  aria-hidden="true"
                  className="absolute left-3.5 top-[14px] h-1 rounded-full"
                  style={{ width: `calc((100% - 1.75rem) * ${lineFill})`, background: accent }}
                />
                <div
                  role="tablist"
                  aria-label={t("bloomline.rewardTrack")}
                  className="absolute inset-0 flex items-start justify-between"
                >
                  {rewardStages.map((stage) => {
                    const isPicked = pickedStage === stage.level;
                    const isNext = nextStage?.level === stage.level;
                    return (
                      <button
                        key={stage.level}
                        type="button"
                        data-reward-stage={stage.level}
                        data-stage-reached={String(stage.reached)}
                        role="tab"
                        aria-selected={isPicked}
                        aria-controls={`bloomline-stage-${stage.level}`}
                        title={`${t("bloomline.lifetimeLevelLabel", { level: stage.level })} · ${
                          stage.reached ? t("bloomline.stageReached") : t("bloomline.stageNotReached")
                        }`}
                        onClick={() => selectedId && setStagePick({ agentId: selectedId, level: stage.level })}
                        className="grid size-7 place-items-center rounded-full border-2 text-[11px] font-bold outline-none transition-shadow [font-variant-numeric:tabular-nums] focus-visible:ring-2 focus-visible:ring-(--accent)"
                        style={{
                          background: stage.reached ? accent : "var(--control)",
                          borderColor: stage.reached || isNext ? accent : "var(--border)",
                          color: stage.reached ? "#0b0b0d" : isNext ? "var(--text-primary)" : "var(--text-secondary)",
                          boxShadow: isPicked ? `0 0 0 3px color-mix(in srgb, ${accent} 40%, transparent)` : undefined,
                        }}
                      >
                        {stage.level}
                      </button>
                    );
                  })}
                </div>
              </div>
            </div>
            {rewardStages.map((stage) => (
              <div
                key={stage.level}
                id={`bloomline-stage-${stage.level}`}
                role="tabpanel"
                hidden={pickedStage !== stage.level}
                className="px-3 pb-3"
              >
                <p className="flex items-center justify-between px-1 pb-2 text-[11px] text-(--text-secondary)">
                  <span>
                    {t("bloomline.lifetimeLevelLabel", { level: stage.level })} ·{" "}
                    {stage.reached ? t("bloomline.stageReached") : t("bloomline.stageNotReached")}
                  </span>
                  <span className="text-(--text-muted)">{t("bloomline.kingdomCredits", { defaultValue: "Kingdom Credits" })}</span>
                </p>
                <ul className="grid grid-cols-[repeat(auto-fill,minmax(10.5rem,1fr))] gap-1.5">
                  {stage.items.map((item) => (
                    <li key={item.id} className="flex items-center gap-2.5 rounded-[8px] bg-(--control)/60 px-2.5 py-1.5">
                      <span
                        className="grid size-8 shrink-0 place-items-center rounded-[7px] bg-(--surface)"
                        style={{ color: stage.reached ? accentText : "var(--text-muted)" }}
                      >
                        <RewardGlyph icon={item.icon} />
                      </span>
                      <span className="min-w-0">
                        <span
                          className={`block truncate text-[12px] font-semibold ${stage.reached ? "text-(--text-primary)" : "text-(--text-secondary)"}`}
                        >
                          {t(`bloomline.${item.labelKey}`)}
                        </span>
                        <span className="inline-flex items-center gap-1 text-[11px] text-(--text-muted) [font-variant-numeric:tabular-nums]">
                          <KingdomCreditGlyph />
                          <span>{item.cost.toLocaleString()}</span>
                        </span>
                      </span>
                    </li>
                  ))}
                </ul>
              </div>
            ))}
          </section>

          {/* Equipped stat counters as compact tiles; full IDs on hover. */}
          <section className={`${cardClass} shrink-0`}>
            <CardHeader
              title={t("bloomline.stats")}
              note={detail?.stats?.length ? t("bloomline.statNamesUnavailable", { defaultValue: "Riot sends no stat names" }) : undefined}
              noteTitle={t("bloomline.statsNote")}
            />
            {detailLoading ? (
              <p role="status" className="px-4 py-4 text-[12px] text-(--text-secondary)">
                {t("bloomline.loadingStats")}
              </p>
            ) : detailError ? (
              <div role="alert" className="space-y-3 px-4 py-4">
                <p className="text-[12px] text-(--signal-neg)">{detailError}</p>
                <CustomButton color="secondary" onClick={onRetry}>
                  {t("bloomline.retry")}
                </CustomButton>
              </div>
            ) : !detail?.stats?.length ? (
              <p className="px-4 py-4 text-[12px] text-(--text-secondary)">
                {t(detail?.stats === null ? "bloomline.statsUnavailable" : "bloomline.noStats")}
              </p>
            ) : (
              <dl className="grid grid-cols-1 gap-2 p-2.5 @md:grid-cols-2 @3xl:grid-cols-3">
                {detail.stats.map((stat, index) => (
                  <div
                    key={`${stat.moduleId ?? stat.numberId}:${index}`}
                    className="flex flex-col-reverse rounded-[8px] bg-(--control)/60 px-3 py-2"
                    title={stat.numberId}
                  >
                    <dt className="min-w-0">
                      <span className="block text-[11px] text-(--text-secondary)">
                        {t("bloomline.statSlot", { number: index + 1 })}
                      </span>
                      <span className="block truncate font-mono text-[10px] text-(--text-muted)">{stat.numberId}</span>
                    </dt>
                    <dd className="text-[18px] font-bold text-(--text-primary) [font-variant-numeric:tabular-nums]">{amount(stat.value)}</dd>
                  </div>
                ))}
              </dl>
            )}
          </section>
        </div>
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
    // The sign-in panel retries every few seconds; blanking it to "Loading"
    // each time made it flash until the sign-in finished.
    setReply((current) => (current?.code === "loginRequired" ? current : null));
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
      {/* The agent list and the detail scroll on their own, so the list stays put. */}
      {!loading && reply.success && agents.length > 0 ? (
        <div className="flex min-h-0 flex-1 flex-col" lang={i18n.language}>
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
        </div>
      ) : (
      <div className={pageBodyClass} lang={i18n.language}>
        {loading ? (
          <p role="status" className="py-8 text-[13px] text-(--text-secondary)">
            {t("bloomline.loading")}
          </p>
        ) : reply.code === "loginRequired" ? (
          <LoginRequiredPanel
            title={t("bloomline.loginRequired")}
            description={t("bloomline.loginDescription")}
            // Not `refresh`: these automatic retries are not user refreshes.
            onRetry={() => setReload((value) => value + 1)}
          />
        ) : !reply.success ? (
          <div role="alert" className="py-5">
            <p className="text-[13px] text-(--signal-neg)">{errorText(reply)}</p>
            <p className="mt-2 text-[12px] text-(--text-secondary)">{t("bloomline.retryHint")}</p>
          </div>
        ) : (
          <div className="py-8">
            <p className="text-[14px] font-medium">{t("bloomline.empty")}</p>
            <p className="mt-2 text-[13px] text-(--text-secondary)">
              {t("bloomline.emptyDescription")}
            </p>
          </div>
        )}
      </div>
      )}
    </div>
  );
};

export default Bloomline;
