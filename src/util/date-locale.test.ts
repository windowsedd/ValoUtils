import { describe, expect, test } from "bun:test";
import { readdirSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { dateLocale } from "./date-locale";

describe("dateLocale", () => {
	test("dates follow the app's language, not Windows", () => {
		expect(dateLocale("zh-TW", "en-US")).toBe("zh-TW");
		expect(dateLocale("ko", "en-US")).toBe("ko");
		expect(dateLocale("en", "zh-TW")).toBe("en");
		expect(dateLocale("en", "en-GB")).toBe("en-GB");
	});

	test("no page formats a date in the system's language", () => {
		const src = join(import.meta.dir, "..");
		for (const file of readdirSync(src, { recursive: true, encoding: "utf8" })) {
			if (!/\.tsx?$/.test(file) || file.includes(".test.")) continue;
			// Also toLocaleString(undefined, { ... }), which numbers don't use here.
			expect({ file, found: readFileSync(join(src, file), "utf8").match(/toLocale(Date|Time)String\((undefined|\[\]|\))|toLocaleString\((undefined|\[\]), \{ ?(dateStyle|month|day)/g) }).toEqual({ file, found: null });
		}
	});
});
