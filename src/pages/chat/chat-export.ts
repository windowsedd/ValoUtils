import { nameReplacer } from "./chat-names";

/** Whose names an exported picture leaves out. */
export const HIDE_NAMES = ["none", "party", "all"] as const;
export type HideNames = (typeof HIDE_NAMES)[number];

/** Someone whose name may be typed in the chat, and what stands in for it. */
export type ExportPlayer = { name: string; label: string; outsideParty: boolean };

/** Width of the exported sheet, in CSS pixels. */
const SHEET_WIDTH = 760;
/** Chromium can't make a canvas with a side longer than this. */
const MAX_CANVAS_SIDE = 65_535;

/** 2x for sharp text, less only when a very long chat wouldn't fit one canvas. */
export const exportScale = (height: number) => Math.min(2, MAX_CANVAS_SIDE / Math.max(1, height));

/** "valoutils-chat-ascent-2026-12-23", without an extension; the map is left out when unknown. */
export const exportFileName = (map: string, at: number) => {
  const date = new Date(at);
  const day = [date.getFullYear(), date.getMonth() + 1, date.getDate()].map((part) => String(part).padStart(2, "0")).join("-");
  const place = map.toLowerCase().replace(/[^\p{L}\p{N}]+/gu, "-").replace(/^-|-$/g, "");
  return ["valoutils-chat", place, day].filter(Boolean).join("-");
};

/**
 * Prepares cloned chat markup for the picture: no buttons, message times shown
 * (they only appear on hover in the app), dates instead of "Yesterday", and with `hideNames` each sender is
 * their agent, or `hiddenName` when that isn't known.
 */
const prepareClone = (root: HTMLElement, hideNames: HideNames, hiddenName: string, players: readonly ExportPlayer[]) => {
  for (const node of root.querySelectorAll("[data-export-skip]")) node.remove();
  for (const node of root.querySelectorAll<HTMLElement>("[data-export-show]")) node.style.opacity = "1";
  for (const node of root.querySelectorAll<HTMLElement>("[data-export-text]")) node.textContent = node.dataset.exportText ?? "";
  if (hideNames === "none") return;
  const replaceNames = nameReplacer(players.filter((player) => hideNames === "all" || !player.outsideParty));
  for (const node of root.querySelectorAll("[data-export-body]")) node.textContent = replaceNames(node.textContent ?? "");
  for (const node of root.querySelectorAll("[data-speaker-names]")) node.remove();
  // "party" keeps only names known to be outside your party, so a doubt never shows a friend.
  const hidden = hideNames === "party" ? '[data-sender-name]:not([data-sender-name="outside-party"])' : "[data-sender-name]";
  for (const node of root.querySelectorAll(hidden)) {
    const agent = node.parentElement?.querySelector("[data-sender-agent]");
    // With no known agent there is no art: the avatar is the name's first letter
    // and the agent label only says so.
    const avatar = node.closest("article")?.firstElementChild;
    const agentKnown = avatar?.tagName === "IMG";
    if (avatar && !agentKnown) avatar.textContent = "?";
    node.textContent = (agentKnown && agent?.textContent) || hiddenName;
    agent?.remove();
  }
};

export type ExportOptions = {
  hideNames: HideNames;
  hiddenName: string;
  players: readonly ExportPlayer[];
  /** The saved AI summary, shown between the match card and the chat. */
  summary?: { title: string; text: string };
};

const summaryCard = ({ title, text }: { title: string; text: string }) => {
  const card = document.createElement("section");
  card.dataset.exportSummary = "";
  card.className = "mt-3 rounded-[8px] border border-(--border) bg-(--control)/50 px-4 py-3";
  const heading = document.createElement("p");
  heading.className = "mb-1.5 text-[11px] font-semibold text-(--accent-selected)";
  heading.textContent = title;
  const body = document.createElement("p");
  body.className = "whitespace-pre-wrap wrap-anywhere text-[12px] leading-5 text-(--text-primary)";
  // So hidden names are taken out of it like out of a message.
  body.dataset.exportBody = "";
  body.textContent = text;
  card.append(heading, body);
  return card;
};

/**
 * Lays out a copy of the whole saved chat in `source` (match card and every
 * line) off screen, runs `use` on it, then removes it. The live thread scrolls,
 * so it can't be captured itself.
 */
const withSheet = async <T>(
  source: HTMLElement,
  { hideNames, hiddenName, players, summary }: ExportOptions,
  use: (sheet: HTMLElement) => Promise<T>,
): Promise<T> => {
  const header = source.querySelector<HTMLElement>("[data-saved-match-header]");
  const log = source.querySelector<HTMLElement>("[role=log]");
  if (!log) throw new Error("No chat to export");
  const stage = document.createElement("div");
  stage.setAttribute("aria-hidden", "true");
  stage.style.cssText = "position:fixed;left:-10000px;top:0;pointer-events:none";
  const sheet = document.createElement("div");
  sheet.style.cssText = `width:${SHEET_WIDTH}px;padding:16px;background:var(--surface)`;
  if (header) sheet.append(header.cloneNode(true));
  if (summary) sheet.append(summaryCard(summary));
  const lines = log.cloneNode(true) as HTMLElement;
  lines.style.cssText = "overflow:visible;height:auto;flex:none";
  sheet.append(lines);
  prepareClone(sheet, hideNames, hiddenName, players);
  stage.append(sheet);
  document.body.append(stage);
  try {
    return await use(sheet);
  } finally {
    stage.remove();
  }
};

/**
 * The page's own <img>s cache art without CORS headers, which a cached read
 * would then be refused for, leaving portraits and map art blank.
 */
const FRESH: RequestInit = { cache: "no-store" };

/** The saved chat as one tall PNG. */
export const renderChatImage = (source: HTMLElement, options: ExportOptions): Promise<Blob> =>
  withSheet(source, options, async (sheet) => {
    const { domToBlob } = await import("modern-screenshot");
    const height = sheet.offsetHeight;
    return domToBlob(sheet, {
      width: SHEET_WIDTH,
      height,
      scale: exportScale(height),
      type: "image/png",
      fetch: { requestInit: FRESH },
    });
  });

/** Art as a small data URL, at twice the size it is shown. */
const inlineArt = async (url: string, shownWidth: number) => {
  const bitmap = await createImageBitmap(await (await fetch(url, FRESH)).blob());
  const scale = Math.min(1, (shownWidth * 2) / bitmap.width);
  const canvas = document.createElement("canvas");
  canvas.width = Math.max(1, Math.round(bitmap.width * scale));
  canvas.height = Math.max(1, Math.round(bitmap.height * scale));
  canvas.getContext("2d")?.drawImage(bitmap, 0, 0, canvas.width, canvas.height);
  bitmap.close();
  return canvas.toDataURL("image/webp", 0.85);
};

/** The app's styles without web fonts, so the saved page never goes online. */
const pageStyles = () =>
  [...document.styleSheets]
    .flatMap((sheet) => {
      try {
        return [...sheet.cssRules];
      } catch {
        return []; // Another site's stylesheet can't be read.
      }
    })
    .filter((rule) => !(rule instanceof CSSImportRule) && !(rule instanceof CSSFontFaceRule))
    .map((rule) => rule.cssText)
    .join("\n");

const escapeHtml = (text: string) =>
  text.replace(/[&<>"]/g, (char) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;" })[char]!);

/** A standalone page. Its policy blocks scripts and every network request. */
export const chatHtmlDocument = (title: string, language: string, styles: string, body: string) =>
  `<!DOCTYPE html>
<html lang="${escapeHtml(language)}" class="dark">
<head>
<meta charset="utf-8">
<meta http-equiv="Content-Security-Policy" content="default-src 'none'; style-src 'unsafe-inline'; img-src data:">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>${escapeHtml(title)}</title>
<style>${styles.replace(/<\/style/gi, "<\\/style")}
html, body { height: auto; overflow: auto; margin: 0; background: var(--surface); user-select: text; }</style>
</head>
<body>
${body}
</body>
</html>
`;

/** The saved chat as one HTML file: selectable text, art and styles included. */
export const renderChatHtml = (
  source: HTMLElement,
  options: ExportOptions & { title: string; language: string },
): Promise<string> =>
  withSheet(source, options, async (sheet) => {
    const images = [...sheet.querySelectorAll("img")];
    const widths = new Map<string, number>();
    for (const image of images) widths.set(image.src, Math.max(widths.get(image.src) ?? 0, image.offsetWidth));
    const art = new Map<string, string>();
    await Promise.all(
      [...widths].map(async ([url, width]) => {
        // Missing art shouldn't cost the whole export.
        art.set(url, await inlineArt(url, width || SHEET_WIDTH).catch(() => ""));
      }),
    );
    for (const image of images) {
      const data = art.get(image.src);
      image.removeAttribute("loading");
      if (data) image.src = data;
      else image.removeAttribute("src");
    }
    sheet.style.cssText = `max-width:${SHEET_WIDTH}px;margin:0 auto;padding:16px;box-sizing:border-box`;
    return chatHtmlDocument(options.title, options.language, pageStyles(), sheet.outerHTML);
  });

/** Base64 without the data-URL prefix, as `save_png` takes it. */
export const blobToBase64 = (blob: Blob) =>
  new Promise<string>((resolve, reject) => {
    const reader = new FileReader();
    reader.onload = () => resolve(String(reader.result).split(",")[1] ?? "");
    reader.onerror = () => reject(reader.error ?? new Error("Could not read the image"));
    reader.readAsDataURL(blob);
  });
