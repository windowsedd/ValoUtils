import { afterEach, describe, expect, mock, test } from "bun:test";

const i18n = { language: "en" };
mock.module("@/i18n/config", () => ({ default: i18n }));
const { englishQueueLabel, queueLabel } = await import("./valorant-queues");

afterEach(() => {
	i18n.language = "en";
});

describe("queueLabel", () => {
	test("names modes as the game does, in the app's language", () => {
		i18n.language = "zh-TW";
		expect(queueLabel("competitive")).toBe("競技模式");
		expect(queueLabel("Swiftplay")).toBe("超速衝點");
		expect(queueLabel("skirmish2v2")).toBe("火線交鋒 2v2");
		expect(queueLabel("")).toBe("自訂對戰");
		i18n.language = "ko";
		expect(queueLabel("competitive")).toBe("경쟁전");
		i18n.language = "en";
		expect(queueLabel("skirmishascension1v1")).toBe("Skirmish: Ascension 1v1");
	});

	test("an unknown mode keeps Riot's id, and AI prompts stay English", () => {
		i18n.language = "zh-TW";
		expect(queueLabel("brandnew")).toBe("brandnew");
		expect(englishQueueLabel("hurm")).toBe("Team Deathmatch");
	});
});
