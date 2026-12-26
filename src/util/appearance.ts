import { getCurrentWebview } from "@tauri-apps/api/webview";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { FONT_FILE_FAMILY, loadFontFile } from "./font-file";

/**
 * Font and interface size (Settings → General → Appearance). Both are kept in
 * localStorage, like the language, so they apply before the first page paints.
 */
export type FontId =
	| "default"
	| "huninn"
	| "goround"
	| "iansui"
	| "wenkai"
	| "marker"
	| "hachi"
	| "mochiy"
	| "fredoka"
	| "nunito"
	| "baloo"
	| "comic"
	| "gaegu"
	| "cute"
	| "pixel"
	| "custom"
	| "file";

type FontPreset = {
	id: Exclude<FontId, "default" | "custom" | "file">;
	/** The font's own name; not translated. */
	name: string;
	/** Google Fonts families, loaded only once the font is needed. */
	google: string;
	/** Latin first, then partners for Chinese and Korean, so every language matches. */
	stack: string;
	/** Families drawn much smaller than the others, with the percent to enlarge them by. */
	scale?: Record<string, number>;
};

export const CUTE_FONTS: readonly FontPreset[] = [
	{ id: "huninn", name: "Huninn 粉圓", google: "family=Huninn&family=Jua", stack: '"Huninn", "Jua"' },
	{ id: "goround", name: "Chiron GoRound", google: "family=Chiron+GoRound+TC:wght@400..800", stack: '"Chiron GoRound TC"' },
	{ id: "iansui", name: "Iansui 芫荽", google: "family=Iansui&family=Gaegu:wght@400;700", stack: '"Iansui", "Gaegu"' },
	{ id: "wenkai", name: "WenKai 霞鶩文楷", google: "family=LXGW+WenKai+TC:wght@400;700&family=Gaegu:wght@400;700", stack: '"LXGW WenKai TC", "Gaegu"' },
	{ id: "marker", name: "Marker 霞鶩漫黑", google: "family=LXGW+Marker+Gothic&family=Jua", stack: '"LXGW Marker Gothic", "Jua"' },
	{ id: "hachi", name: "Hachi Maru Pop", google: "family=Hachi+Maru+Pop&family=Iansui&family=Gaegu:wght@400;700", stack: '"Hachi Maru Pop", "Iansui", "Gaegu"' },
	{ id: "mochiy", name: "Mochiy Pop", google: "family=Mochiy+Pop+One&family=Huninn&family=Jua", stack: '"Mochiy Pop One", "Huninn", "Jua"' },
	{ id: "fredoka", name: "Fredoka", google: "family=Fredoka:wght@400..700&family=Huninn&family=Jua", stack: '"Fredoka", "Huninn", "Jua"' },
	{ id: "nunito", name: "Nunito", google: "family=Nunito:wght@400..800&family=Huninn&family=Jua", stack: '"Nunito", "Huninn", "Jua"' },
	{ id: "baloo", name: "Baloo", google: "family=Baloo+2:wght@400..800&family=Chiron+GoRound+TC:wght@400..800", stack: '"Baloo 2", "Chiron GoRound TC"' },
	{ id: "comic", name: "Comic Neue", google: "family=Comic+Neue:wght@400;700&family=Iansui&family=Gaegu:wght@400;700", stack: '"Comic Neue", "Iansui", "Gaegu"' },
	{ id: "gaegu", name: "Gaegu", google: "family=Gaegu:wght@400;700&family=LXGW+WenKai+TC:wght@400;700", stack: '"Gaegu", "LXGW WenKai TC"', scale: { Gaegu: 122 } },
	{ id: "cute", name: "Cute Font", google: "family=Cute+Font&family=Huninn", stack: '"Cute Font", "Huninn"', scale: { "Cute Font": 145 } },
	{ id: "pixel", name: "Pixel", google: "family=Pixelify+Sans:wght@400..700&family=DotGothic16", stack: '"Pixelify Sans", "DotGothic16"' },
];

const FALLBACK = '"Archivo", "Segoe UI", sans-serif';

const FONT_KEY = "valoutils.font";
const CUSTOM_FONT_KEY = "valoutils.font-custom";
const SIZE_KEY = "valoutils.size";
const TEXT_KEY = "valoutils.text-size";

/** A family name as typed, without the characters that would end a CSS string. */
export const cleanFontName = (name: string) => name.replace(/["\\\n\r;{}]/g, "").trim().slice(0, 80);

const preset = (id: FontId) => CUTE_FONTS.find((font) => font.id === id);

/** The CSS for a choice, or null for the app's own font. */
export const fontStack = (id: FontId, custom = ""): string | null => {
	const typed = id === "file" ? FONT_FILE_FAMILY : id === "custom" ? cleanFontName(custom) : "";
	const own = preset(id)?.stack ?? (typed && `"${typed}"`);
	return own ? `${own}, ${FALLBACK}` : null;
};

export const savedFont = (): FontId => {
	const saved = localStorage.getItem(FONT_KEY) as FontId | null;
	return saved && (saved === "custom" || saved === "file" || preset(saved)) ? saved : "default";
};
export const savedCustomFont = () => localStorage.getItem(CUSTOM_FONT_KEY) ?? "";

/** Adds `size-adjust` to the faces of the families in `scale`, leaving their partners alone. */
export const scaleFaces = (css: string, scale: Record<string, number> = {}) =>
	css.replace(/@font-face\s*{\s*font-family:\s*'([^']+)';/g, (rule, family: string) =>
		scale[family] ? `${rule}\n  size-adjust: ${scale[family]}%;` : rule,
	);

const loading = new Set<FontId>();
/** Adds a font's Google stylesheet once. Offline, the fallback fonts stay until a later try. */
export const loadFont = async (id: FontId) => {
	const font = preset(id);
	if (!font || loading.has(id)) return;
	loading.add(id);
	try {
		const reply = await fetch(`https://fonts.googleapis.com/css2?${font.google}&display=swap`);
		if (!reply.ok) throw new Error(`Google Fonts answered ${reply.status}`);
		const style = document.createElement("style");
		style.dataset.font = id;
		style.textContent = scaleFaces(await reply.text(), font.scale);
		document.head.append(style);
	} catch (error) {
		loading.delete(id);
		console.warn(`Could not load the ${font.name} font`, error);
	}
};

const applyFont = (id: FontId, custom: string) => {
	void loadFont(id);
	if (id === "file") loadFontFile().catch((error) => console.error("Could not read the saved font file", error));
	const root = document.documentElement.style;
	const stack = fontStack(id, custom);
	for (const [name, value] of [
		["--font-ui", stack],
		// Numbers use the monospace font by default, which would stand out.
		["--font-numbers", stack],
		["--font-features", stack ? "normal" : null],
		// Most cute fonts have one weight; a faked bold clogs dense Chinese characters.
		["--font-synthesis", preset(id) ? "none" : null],
	] as const) {
		if (value) root.setProperty(name, value);
		else root.removeProperty(name);
	}
};

export const setFont = (id: FontId, custom = savedCustomFont()) => {
	localStorage.setItem(FONT_KEY, id);
	localStorage.setItem(CUSTOM_FONT_KEY, cleanFontName(custom));
	applyFont(id, custom);
};

/** Whether Windows has the font: text drawn with it differs from both fallbacks. */
export const isFontInstalled = (name: string): boolean => {
	const family = cleanFontName(name);
	const context = document.createElement("canvas").getContext("2d");
	if (!family || !context) return false;
	const width = (font: string) => {
		context.font = `72px ${font}`;
		return context.measureText("mmMwWLli10O&字한").width;
	};
	return ["monospace", "serif"].some((base) => width(`"${family}", ${base}`) !== width(base));
};

/** Percent. */
export type SizeRange = { min: number; max: number; step: number; default: number };
/** Everything, through the webview's zoom. */
export const SIZE: SizeRange = { min: 80, max: 200, step: 5, default: 100 };
/** Only the words; controls keep their size, so there is less room to grow. */
export const TEXT: SizeRange = { min: 80, max: 150, step: 5, default: 100 };
/** The window's minimum size in tauri.conf.json, which every page is laid out for. */
const LAYOUT = { width: 760, height: 596 };

export const clampSize = (value: number, range: SizeRange = SIZE) =>
	Number.isFinite(value) ? Math.min(range.max, Math.max(range.min, Math.round(value))) : range.default;

export const savedSize = () => clampSize(Number(localStorage.getItem(SIZE_KEY) ?? SIZE.default));
export const savedTextSize = () => clampSize(Number(localStorage.getItem(TEXT_KEY) ?? TEXT.default), TEXT);

/** scripts/postcss-text-scale.js multiplies every text size by this. */
const applyTextSize = (value: number) => {
	const root = document.documentElement.style;
	if (value === TEXT.default) root.removeProperty("--text-scale");
	else root.setProperty("--text-scale", String(value / 100));
};

export const setTextSize = (value: number) => {
	const size = clampSize(value, TEXT);
	localStorage.setItem(TEXT_KEY, String(size));
	applyTextSize(size);
};

/** The size that still leaves pages the room they need; a small window can't show a large one. */
export const fittingSize = (wanted: number, width: number, height: number) =>
	wanted <= 100 ? wanted : Math.max(100, Math.min(wanted, Math.floor(Math.min(width / LAYOUT.width, height / LAYOUT.height) * 100)));

let applied = SIZE.default;
const listeners = new Set<() => void>();
/** For useSyncExternalStore: `savedSize`, and the size in use, which can be below it. */
export const subscribeSize = (listener: () => void) => {
	listeners.add(listener);
	return () => {
		listeners.delete(listener);
	};
};
export const appliedSize = () => applied;

const fitSize = async () => {
	const appWindow = getCurrentWindow();
	const [size, scale] = await Promise.all([appWindow.innerSize(), appWindow.scaleFactor()]);
	// A minimized window reports no size.
	if (!size.width || !size.height) return;
	const next = fittingSize(savedSize(), size.width / scale, size.height / scale);
	if (next === applied) return;
	await getCurrentWebview().setZoom(next / 100);
	applied = next;
	for (const listener of listeners) listener();
};

export const setSize = (value: number) => {
	localStorage.setItem(SIZE_KEY, String(clampSize(value)));
	for (const listener of listeners) listener();
	return fitSize();
};

/** Applies the saved choices at startup and keeps the size fitting the window. */
export const startAppearance = () => {
	applyFont(savedFont(), savedCustomFont());
	applyTextSize(savedTextSize());
	const fit = () => void fitSize().catch((error) => console.error("Could not set the interface size", error));
	fit();
	let timer: ReturnType<typeof setTimeout> | undefined;
	getCurrentWindow()
		.onResized(() => {
			clearTimeout(timer);
			timer = setTimeout(fit, 120);
		})
		.catch((error) => console.error("Could not follow the window size", error));
};
