import { describe, expect, test } from "bun:test";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { fontFileProblem } from "./font-file";
import { clampSize, cleanFontName, CUTE_FONTS, fittingSize, fontStack, scaleFaces } from "./appearance";

const root = join(import.meta.dir, "../..");

describe("font", () => {
	test("each cute font loads every family it names and ends in the app's own font", () => {
		for (const font of CUTE_FONTS) {
			for (const [, family] of font.stack.matchAll(/"([^"]+)"/g)) expect(font.google).toContain(`family=${family!.replaceAll(" ", "+")}`);
			expect(fontStack(font.id)).toEndWith('"Archivo", "Segoe UI", sans-serif');
		}
	});

	test("only the small family is enlarged, not its Chinese partner", () => {
		const css = "/* latin */\n@font-face {\n  font-family: 'Cute Font';\n  src: url(a);\n}\n@font-face {\n  font-family: 'Huninn';\n  src: url(b);\n}";
		const scaled = scaleFaces(css, { "Cute Font": 145 });
		expect(scaled).toContain("'Cute Font';\n  size-adjust: 145%;");
		expect(scaled.match(/size-adjust/g)).toHaveLength(1);
		expect(scaleFaces(css)).toBe(css);
		for (const font of CUTE_FONTS) for (const family of Object.keys(font.scale ?? {})) expect(font.stack).toContain(`"${family}"`);
	});

	test("a typed font name can't break out of the CSS string", () => {
		expect(cleanFontName('  My "Font"; } \\ ')).toBe("My Font");
		expect(fontStack("custom", 'Comic Sans MS"')).toStartWith('"Comic Sans MS", ');
		expect(fontStack("custom", "  ")).toBeNull();
		expect(fontStack("default")).toBeNull();
	});
});

describe("font file", () => {
	test("only font files of a sensible size are read", () => {
		expect(fontFileProblem("My Font.TTF", 5_000_000)).toBeNull();
		expect(fontFileProblem("a.woff2", 1)).toBeNull();
		expect(fontFileProblem("collection.ttc", 1)).toBe("type");
		expect(fontFileProblem("ttf", 1)).toBe("type");
		expect(fontFileProblem("a.otf", 0)).toBe("size");
		expect(fontFileProblem("a.otf", 41 * 1024 * 1024)).toBe("size");
		expect(fontStack("file")).toBe('"ValoUtils Font File", "Archivo", "Segoe UI", sans-serif');
	});
});

describe("size", () => {
	test("sizes are whole percents within range, and nonsense is the default", () => {
		expect([clampSize(10), clampSize(112.4), clampSize(900), clampSize(Number.NaN)]).toEqual([80, 112, 200, 100]);
	});

	test("a large size is held back until the window has room, never below 100%", () => {
		expect(fittingSize(150, 1920, 1080)).toBe(150);
		expect(fittingSize(150, 1000, 720)).toBe(128);
		expect(fittingSize(150, 760, 560)).toBe(100);
		expect(fittingSize(80, 760, 560)).toBe(80);
	});

	test("the window minimum it relies on matches the app, and the app may set the zoom", () => {
		const [window] = JSON.parse(readFileSync(join(root, "src-tauri/tauri.conf.json"), "utf8")).app.windows;
		expect(fittingSize(200, window.minWidth, 9999)).toBe(100);
		expect(fittingSize(200, 9999, window.minHeight)).toBe(100);
		expect(fittingSize(200, window.minWidth * 1.5, window.minHeight * 1.5)).toBe(150);
		expect(readFileSync(join(root, "src-tauri/capabilities/default.json"), "utf8")).toContain("core:webview:allow-set-webview-zoom");
	});
});
