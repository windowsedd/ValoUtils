import { expect, test } from "bun:test";
import type { ChatMessage } from "@/types/chat";
import { chatMessageKey } from "./chat-model";
import { autoTranslateLines, chunked, translatableBodies, translationsByMessage } from "./chat-translation";

const line = (id: string, body: string) => ({ id, conversationId: "m-all@x", body }) as ChatMessage;

test("each different line with words is translated once, in chat order", () => {
  const lines = [line("1", "太扯了吧"), line("2", "gg"), line("3", " gg "), line("4", "??"), line("5", "15"), line("6", "██████ a"), line("7", "안녕")];
  expect(translatableBodies(lines)).toEqual(["太扯了吧", "gg", "안녕"]);
  expect(chunked([1, 2, 3, 4, 5], 2)).toEqual([[1, 2], [3, 4], [5]]);
  expect(chunked([], 2)).toEqual([]);
});

test("repeated lines share a translation and unchanged ones show none", () => {
  const lines = [line("1", "太扯了吧"), line("2", "GG"), line("3", "太扯了吧 "), line("4", "failed")];
  const shown = translationsByMessage(lines, new Map([["太扯了吧", "that's crazy"], ["GG", "gg"]]));
  expect(shown).toEqual({ [chatMessageKey(lines[0]!)]: "that's crazy", [chatMessageKey(lines[2]!)]: "that's crazy" });
});

test("auto-translate skips your own lines, shorthand, lines already done and ones already in your language", () => {
  const lines = [line("1", "rush B 吧"), line("2", "gg wp!"), line("3", "안녕하세요"), line("4", "ナイス"), line("5", "watch flank"), line("6", "asked before"), { ...line("7", "my line"), isSelf: true }];
  const done = new Map([["asked before", null]]);
  expect(autoTranslateLines(lines, done, "zh-TW")).toEqual(["안녕하세요", "ナイス", "watch flank"]);
  expect(autoTranslateLines(lines, done, "ko")).toEqual(["rush B 吧", "ナイス", "watch flank"]);
  expect(autoTranslateLines(lines, done, "JA")).toEqual(["rush B 吧", "안녕하세요", "watch flank"]);
  expect(autoTranslateLines(Array.from({ length: 60 }, (_, i) => line(String(i), `word ${"a".repeat(i + 1)}`)), new Map(), "en")).toHaveLength(40);
});
