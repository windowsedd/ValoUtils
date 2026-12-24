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

const sameText = (a: string, b: string) => a.trim().toLocaleLowerCase() === b.trim().toLocaleLowerCase();

/** Translations by message key, leaving out lines that were already in the target language. */
export const translationsByMessage = (
  messages: readonly ChatMessage[],
  byBody: ReadonlyMap<string, string>,
): Record<string, string> => {
  const result: Record<string, string> = {};
  for (const message of messages) {
    const translated = byBody.get(message.body.trim());
    if (translated && !sameText(translated, message.body)) result[chatMessageKey(message)] = translated;
  }
  return result;
};
