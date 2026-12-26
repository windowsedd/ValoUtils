import { localize } from "./valorant-assets";

const name = (en: string, zhTW: string, ko: string) => ({ "en-US": en, "zh-TW": zhTW, "ko-KR": ko });
type QueueName = ReturnType<typeof name>;

/** Riot's raw queue ids -> the names the game shows, as listed by valorant-api.com. */
const QUEUES: Record<string, QueueName> = {
  competitive: name("Competitive", "競技模式", "경쟁전"),
  unrated: name("Unrated", "一般模式", "일반전"),
  swiftplay: name("Swiftplay", "超速衝點", "신속플레이"),
  spikerush: name("Spike Rush", "輻能搶攻戰", "스파이크 돌격"),
  deathmatch: name("Deathmatch", "死鬥模式", "데스매치"),
  ggteam: name("Escalation", "超激進戰", "에스컬레이션"),
  hurm: name("Team Deathmatch", "團隊死鬥模式", "팀 데스매치"),
  onefa: name("Replication", "複製亂戰", "복제"),
  newmap: name("New Map", "新地圖", "새로운 맵"),
  snowball: name("Snowball Fight", "打雪仗", "눈싸움"),
  premier: name("Premier", "Premier", "프리미어"),
  dodgeball: name("Knockout", "殲滅戰", "전멸전"),
  fortcollins: name("Retake", "奪還作戰", "탈환전"),
  valaram: name("All Random One Site", "隨機單點", "무작위 총격전"),
  aros_replication: name("All Random One Site: Replication", "隨機單點：複製亂戰", "무작위 총격전: 복제"),
  abilitydraftarena: name("Gauntlet: Glitched", "大亂鬥：異常", "건틀릿: 시스템 오류"),
  skirmish: name("Skirmish", "火線交鋒", "난투"),
  skirmishascension: name("Skirmish: Ascension", "火線交鋒：晉級賽", "초월 난투"),
  /** Custom games report an empty queue id. */
  "": name("Custom", "自訂對戰", "사용자 설정 게임"),
};

const queueName = (queueId: string): { name: QueueName; format: string } | null => {
  // Skirmish queues carry their format: skirmish2v2 is "Skirmish 2v2".
  const skirmish = /^(skirmish(?:ascension)?)(\d+v\d+)$/.exec(queueId);
  const name = QUEUES[skirmish?.[1] ?? queueId];
  return name ? { name, format: skirmish?.[2] ?? "" } : null;
};

/** A queue's name in the app's language; an unknown one keeps Riot's id. */
export const queueLabel = (queueId: string | null | undefined): string => {
  const queue = queueName((queueId ?? "").toLowerCase());
  return queue ? [localize(queue.name), queue.format].filter(Boolean).join(" ") : (queueId ?? "");
};

/** The English name, for AI prompts, which are written in English. */
export const englishQueueLabel = (queueId: string | null | undefined): string => {
  const queue = queueName((queueId ?? "").toLowerCase());
  return queue ? [queue.name["en-US"], queue.format].filter(Boolean).join(" ") : (queueId ?? "");
};

/**
 * Chip styling for a queue — ranked play is the only one that gets colour.
 *
 * Returns classes rather than a hex so the chip reads from the design tokens.
 * It used to hand back Riot red, which put every competitive match behind the
 * app's negative signal colour and made a routine mode label look like a
 * warning; the accent says "notable" without saying "bad".
 */
export const queueAccent = (queueId: string | null | undefined) =>
  (queueId ?? "").toLowerCase() === "competitive"
    ? "border-(--accent-border) bg-(--accent-soft) text-(--accent-selected)"
    : "border-(--border) bg-(--control) text-(--text-secondary)";
