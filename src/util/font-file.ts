/**
 * The player's own font file (Settings → General → Appearance). The app keeps a
 * copy in IndexedDB, so the original can be moved or deleted.
 */
export const FONT_FILE_FAMILY = "ValoUtils Font File";
export const FONT_FILE_TYPES = [".ttf", ".otf", ".woff", ".woff2"];
export const FONT_FILE_MAX_MB = 40;

const NAME_KEY = "valoutils.font-file";
const STORE = "files";
const RECORD = "font";

/** Why a file can't be used, as a key under `settings.fontFileErrors`, or null. */
export const fontFileProblem = (name: string, size: number): "type" | "size" | null => {
	if (!FONT_FILE_TYPES.some((type) => name.toLowerCase().endsWith(type))) return "type";
	return size === 0 || size > FONT_FILE_MAX_MB * 1024 * 1024 ? "size" : null;
};

/** The saved file's name; empty when there is none. */
export const savedFontFileName = () => localStorage.getItem(NAME_KEY) ?? "";

const settled = <T>(request: IDBRequest<T>) =>
	new Promise<T>((resolve, reject) => {
		request.onsuccess = () => resolve(request.result);
		request.onerror = () => reject(request.error ?? new Error("The font storage failed"));
	});

const withStore = async <T>(mode: IDBTransactionMode, work: (store: IDBObjectStore) => IDBRequest<T>): Promise<T> => {
	const opening = indexedDB.open("valoutils-fonts", 1);
	opening.onupgradeneeded = () => opening.result.createObjectStore(STORE);
	const database = await settled(opening);
	try {
		const transaction = database.transaction(STORE, mode);
		const done = new Promise<void>((resolve, reject) => {
			transaction.oncomplete = () => resolve();
			transaction.onabort = () => reject(transaction.error ?? new Error("The font storage is full"));
		});
		const result = await settled(work(transaction.objectStore(STORE)));
		await done;
		return result;
	} finally {
		database.close();
	}
};

let url = "";
/** Shows `file` as the font. A stylesheet rule rather than document.fonts, so exported chat pictures find it. */
const useFile = (file: Blob | null) => {
	document.querySelector("style[data-font-file]")?.remove();
	if (url) URL.revokeObjectURL(url);
	url = file ? URL.createObjectURL(file) : "";
	if (!url) return;
	const style = document.createElement("style");
	style.dataset.fontFile = "";
	style.textContent = `@font-face { font-family: "${FONT_FILE_FAMILY}"; src: url("${url}"); font-display: swap; }`;
	document.head.append(style);
};

/** Checks, saves and shows a chosen file. Rejects with a `settings.fontFileErrors` key. */
export const saveFontFile = async (file: File) => {
	const problem = fontFileProblem(file.name, file.size);
	if (problem) throw problem;
	const data = await file.arrayBuffer();
	// The browser's own check: a renamed or damaged file fails here.
	await new FontFace(FONT_FILE_FAMILY, data).load().catch(() => {
		throw "broken";
	});
	const copy = new Blob([data]);
	await withStore("readwrite", (store) => store.put(copy, RECORD)).catch(() => {
		throw "storage";
	});
	localStorage.setItem(NAME_KEY, file.name);
	useFile(copy);
};

/** Shows the saved file, if it isn't already. */
export const loadFontFile = async () => {
	if (url || !savedFontFileName()) return;
	const saved = await withStore<Blob | undefined>("readonly", (store) => store.get(RECORD));
	if (saved) useFile(saved);
	else localStorage.removeItem(NAME_KEY);
};

export const removeFontFile = async () => {
	localStorage.removeItem(NAME_KEY);
	useFile(null);
	await withStore("readwrite", (store) => store.delete(RECORD));
};
