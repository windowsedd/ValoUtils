import { describe, expect, test } from "bun:test";
import { DUMMY_BOT_CID, dummyBotMessages, sameTranscript } from "./use-dummy-bot-chat";

describe("dummy bot chat", () => {
  test("maps the bot transcript onto chat messages", () => {
    const messages = dummyBotMessages(
      [
        { id: "1", body: "$status", isSelf: true, timestamp: "2026-10-04T10:00:00.000Z" },
        { id: "2", body: "Appearing online.", isSelf: false, timestamp: "2026-10-04T10:00:01.000Z" },
      ],
      "ValoUtils Bot",
    );
    expect(messages.map((message) => [message.isSelf, message.senderName, message.conversationId])).toEqual([
      [true, "", DUMMY_BOT_CID],
      [false, "ValoUtils Bot", DUMMY_BOT_CID],
    ]);
    expect(messages[1].sender).not.toBe(messages[0].sender);
  });

  test("an unchanged poll keeps the transcript, a new or rolled line replaces it", () => {
    const line = (id: string) => ({ id, body: id, isSelf: false, timestamp: "" });
    const current = [line("1"), line("2")];
    expect(sameTranscript(current, [line("1"), line("2")])).toBe(true);
    expect(sameTranscript(current, [line("1"), line("2"), line("3")])).toBe(false);
    // At the 200-line cap the count holds while the oldest line drops off.
    expect(sameTranscript(current, [line("2"), line("3")])).toBe(false);
    expect(sameTranscript([], [])).toBe(true);
  });
});
