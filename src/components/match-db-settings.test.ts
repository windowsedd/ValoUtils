import { describe, expect, test } from "bun:test";
import en from "@/i18n/locales/en.json";
import ko from "@/i18n/locales/ko.json";
import zhTW from "@/i18n/locales/zh-TW.json";
import { formatBytes } from "./match-db-settings";

const OTHER_PLAYER_KEYS = [
	"matchDbClearOthers",
	"matchDbClearOthersDesc",
	"matchDbClearOthersDescCount",
	"matchDbClearOthersEmpty",
	"matchDbClearOthersButton",
	"matchDbClearedOthers",
	"matchDbClearedOthersNone",
] as const;

describe("match-db-settings", () => {
	test("formats byte sizes cleanly", () => {
		expect(formatBytes(512)).toBe("512 B");
		expect(formatBytes(2048)).toBe("2.0 KB");
		expect(formatBytes(3 * 1024 * 1024)).toBe("3.0 MB");
	});

	test("provides clear-other-players translations in every locale", () => {
		for (const locale of [en, ko, zhTW]) {
			for (const key of OTHER_PLAYER_KEYS) {
				expect(locale.settings[key].trim().length).toBeGreaterThan(0);
			}
			expect(locale.settings.matchDbClearOthersDescCount).toContain("{{count}}");
			expect(locale.settings.matchDbClearedOthers).toContain("{{matches}}");
		}
	});
});
