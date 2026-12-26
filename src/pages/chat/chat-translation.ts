import type { ChatMessage } from "@/types/chat";
import { chatMessageKey } from "./chat-model";
import { isBlockArt } from "./chat-thread";

/** Lines per request; the backend takes at most this many (`translate::MAX_LINES`). */
export const TRANSLATE_CHUNK = 40;

/** Each different line worth translating once, in chat order: no block art, and none without a letter ("??", "15"). */
export const translatableBodies = (messages: readonly ChatMessage[]): string[] => [
  ...new Set(messages.map((message) => message.body.trim()).filter((body) => /\p{L}/u.test(body) && !isBlockArt(body))),
];

export const chunked = <T>(items: readonly T[], size: number): T[][] =>
  Array.from({ length: Math.ceil(items.length / size) }, (_, index) => items.slice(index * size, (index + 1) * size));

/** Shorthand every player reads as it is; a translator turns "nt" into nonsense. */
const SHORTHAND = new Set("gg ggs ggwp wp gl hf glhf nt ns nc ty tyvm thx np gj ez lol lmao ok xd omg brb afk".split(" "));
const isShorthand = (body: string) => (body.toLowerCase().match(/\p{L}+/gu) ?? []).every((word) => SHORTHAND.has(word));

/** Whether the writing alone shows a line is already Chinese, Japanese or Korean. Latin letters say too little. */
const isInTarget = (body: string, target: string) => {
  const kana = /[\p{Script=Hiragana}\p{Script=Katakana}]/u.test(body);
  const hangul = /\p{Script=Hangul}/u.test(body);
  const language = target.toLowerCase().slice(0, 2);
  if (language === "ko") return hangul;
  if (language === "ja") return kana;
  return language === "zh" && !kana && !hangul && /\p{Script=Han}/u.test(body);
};

/** Other players' newest lines still to translate, at most one request's worth, in chat order. */
export const autoTranslateLines = (
  messages: readonly ChatMessage[],
  done: ReadonlyMap<string, unknown>,
  target: string,
): string[] =>
  translatableBodies(messages.filter((message) => !message.isSelf))
    .filter((body) => !done.has(body) && !isShorthand(body) && !isInTarget(body, target))
    .slice(-TRANSLATE_CHUNK);

const sameText = (a: string, b: string) => a.trim().toLocaleLowerCase() === b.trim().toLocaleLowerCase();

/** Translations by message key, leaving out lines that were already in the target language. */
export const translationsByMessage = (
  messages: readonly ChatMessage[],
  byBody: ReadonlyMap<string, string | null>,
): Record<string, string> => {
  const result: Record<string, string> = {};
  for (const message of messages) {
    const translated = byBody.get(message.body.trim());
    if (translated && !sameText(translated, message.body)) result[chatMessageKey(message)] = translated;
  }
  return result;
};
