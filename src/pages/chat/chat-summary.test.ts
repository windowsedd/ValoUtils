import { expect, test } from "bun:test";
import type { ChatMessage, SavedSpeaker } from "@/types/chat";
import { chatHtmlDocument, exportFileName, exportScale } from "./chat-export";
import { buildChatTranscript } from "./chat-summary";

const line = (sender: string, body: string, extra: Partial<ChatMessage> = {}) =>
  ({ id: body, conversationId: "m-all@x", sender: `${sender}@ap1`, senderName: `${sender}-riot-id`, body, isSelf: false, ...extra }) as ChatMessage;
const speakers: SavedSpeaker[] = [
  { puuid: "p-yoru", name: "Rival#1", agentId: "yoru", ally: false },
  { puuid: "p-sage", name: "Duo#2", agentId: "sage", ally: true },
  { puuid: "p-silent", name: "Friend#9", agentId: "", ally: true, inMyParty: true },
  { puuid: "p-yoru2", name: "", agentId: "yoru", ally: false },
];
const agentName = (id: string) => ({ yoru: "Yoru", sage: "Sage" })[id] ?? "";

test("the AI sees sides and agents, never Riot IDs or PUUIDs", () => {
  const text = buildChatTranscript(
    [
      line("me", "gg\nwp", { isSelf: true, round: { phase: "ingame", round: 13, allyScore: 5, enemyScore: 7 } }),
      line("P-YORU", "duo and Friend#9 are bad"),
      line("p-sage", "smokes?", { round: { phase: "pregame" } }),
      line("p-yoru2", "lol"),
      line("p-stranger", "hi"),
    ],
    speakers,
    agentName,
    "Map: Icebox",
  );
  expect(text.split("\n")).toEqual([
    "Map: Icebox",
    "[Round 13, 5-7] You: gg wp",
    "Enemy Yoru: Ally Sage and a player are bad",
    "[Agent select] Ally Sage: smokes?",
    "Enemy Yoru 2: lol",
    "Player 1: hi",
  ]);
});

test("a chat too long for one request keeps its newest lines", () => {
  const text = buildChatTranscript(
    Array.from({ length: 300 }, (_, index) => line("p-sage", `${index} ${"x".repeat(100)}`)),
    speakers,
    agentName,
    "",
  );
  expect(text.length).toBeLessThan(20_000);
  expect(text.startsWith("(earlier messages left out)\n")).toBe(true);
  expect(text).toContain("Ally Sage: 299 ");
  expect(text).not.toContain("Ally Sage: 0 ");
});

test("export names the file after the map and day and shrinks only huge chats", () => {
  const at = new Date(2026, 11, 3, 23).getTime();
  expect(exportFileName("Icebox", at)).toBe("valoutils-chat-icebox-2026-12-03");
  expect(exportFileName("極地寒港", at)).toBe("valoutils-chat-極地寒港-2026-12-03");
  expect(exportFileName("", at)).toBe("valoutils-chat-2026-12-03");
  expect(exportScale(8_000)).toBe(2);
  expect(exportScale(65_535)).toBe(1);
});

test("the exported page runs nothing, loads nothing and escapes its title", () => {
  const page = chatHtmlDocument('<b>"x"', "zh-TW", "a{}</style><script>", "<p>gg</p>");
  expect(page).toContain("default-src 'none'; style-src 'unsafe-inline'; img-src data:");
  expect(page).toContain("<title>&lt;b&gt;&quot;x&quot;</title>");
  expect(page).toContain('<html lang="zh-TW"');
  expect(page.match(/<\/style>/g)).toHaveLength(1);
});
