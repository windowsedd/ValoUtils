/**
 * Renders the README images with Takumi: each app screenshot framed as a
 * Windows window on the app's own dark ground, plus a hero that shows the
 * wordmark over a window peeking up from the bottom.
 *
 * The screenshots are 1280x800 captures of the app at 2x (2560x1600 PNGs), one
 * per name in SHOTS. They were taken from the real pages fed with made-up
 * data, so no real player shows up. Output is WebP to keep the repo light.
 *
 * Usage: bun run readme:images --shots <dir with live.png, matches.png, ...> [--out assets/readme]
 */
import { existsSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { join, resolve } from "node:path";
import { render } from "takumi-js";
import { container, googleFonts, image, text } from "takumi-js/helpers";
import type { Node } from "takumi-js/helpers";

/** Design tokens from src/index.css, as in generate-banner.ts. */
const TOKEN = {
  ground: "#0f0f11",
  chrome: "#0b0b0d",
  panelRaised: "#222226",
  line: "#29292e",
  border: "#33333a",
  ink: "#ededf0",
  inkDim: "#aaaab2",
  inkFaint: "#777780",
  accent: "#8064e9",
  accentSelected: "#b6a7ff",
  red: "#ff4655",
} as const;

export const SHOTS = ["live", "matches", "chat", "bot", "settings", "about"] as const;
export type ShotName = (typeof SHOTS)[number];

/** Screenshot aspect: 1280x800. */
const SHOT_RATIO = 800 / 1280;

const backdrop = (): Record<string, string> => ({
  backgroundColor: TOKEN.ground,
  backgroundImage: `radial-gradient(60% 70% at 0% 0%, rgba(255,70,85,0.16), transparent 70%), radial-gradient(70% 80% at 100% 100%, rgba(128,100,233,0.22), transparent 70%)`,
});

/** A Windows-style title bar: icon and name on the left, the three controls on the right. */
function titleBar(icon: Uint8Array, height: number): Node {
  // Drawn rather than typed: Archivo has no box or cross glyphs.
  const mark = Math.max(8, Math.round(height * 0.26));
  const slot = (child: Node) =>
    container({ style: { display: "flex", alignItems: "center", justifyContent: "center", width: `${height * 1.3}px`, height: `${height}px` }, children: [child] });
  const minimize = container({ style: { width: `${mark}px`, height: "1px", backgroundColor: TOKEN.inkDim } });
  const maximize = container({ style: { width: `${mark}px`, height: `${mark}px`, border: `1px solid ${TOKEN.inkDim}`, borderRadius: "1px" } });
  const close = container({
    style: { position: "relative", display: "flex", width: `${mark}px`, height: `${mark}px` },
    children: [45, -45].map((angle) =>
      container({
        style: { position: "absolute", left: "0px", top: `${mark / 2}px`, width: `${mark}px`, height: "1px", backgroundColor: TOKEN.inkDim, transform: `rotate(${angle}deg)` },
      }),
    ),
  });
  const glyphs = [slot(minimize), slot(maximize), slot(close)];
  return container({
    style: {
      display: "flex",
      alignItems: "center",
      justifyContent: "space-between",
      height: `${height}px`,
      paddingLeft: `${height * 0.4}px`,
      backgroundColor: TOKEN.chrome,
      borderBottom: `1px solid ${TOKEN.line}`,
    },
    children: [
      container({
        style: { display: "flex", alignItems: "center", gap: `${height * 0.25}px` },
        children: [
          image({ src: icon, width: Math.round(height * 0.5), height: Math.round(height * 0.5) }),
          text("ValoUtils", { fontFamily: "Archivo", fontSize: `${height * 0.36}px`, fontWeight: 500, color: TOKEN.inkDim }),
        ],
      }),
      container({ style: { display: "flex", alignItems: "center" }, children: glyphs }),
    ],
  });
}

/** The app screenshot inside a window frame, `width` wide. */
function windowFrame(shot: Uint8Array, icon: Uint8Array, width: number, visibleHeight?: number): Node {
  const bar = Math.round(width * 0.026);
  const shotHeight = Math.round(width * SHOT_RATIO);
  return container({
    style: {
      display: "flex",
      flexDirection: "column",
      width: `${width}px`,
      height: `${visibleHeight ?? bar + shotHeight}px`,
      overflow: "hidden",
      borderRadius: `${Math.round(width * 0.012)}px`,
      border: `1px solid ${TOKEN.border}`,
      boxShadow: "0 30px 80px rgba(0,0,0,0.55)",
      backgroundColor: TOKEN.chrome,
    },
    children: [titleBar(icon, bar), image({ src: shot, width, height: shotHeight })],
  });
}

export function featureNode(shot: Uint8Array, icon: Uint8Array, width: number): Node {
  const pad = Math.round(width * 0.04);
  return container({
    style: { display: "flex", alignItems: "center", justifyContent: "center", width: "100%", height: "100%", ...backdrop() },
    children: [windowFrame(shot, icon, width - pad * 2)],
  });
}

export function featureSize(width: number) {
  const pad = Math.round(width * 0.04);
  const inner = width - pad * 2;
  return { width, height: Math.round(inner * 0.026) + Math.round(inner * SHOT_RATIO) + pad * 2 };
}

const FEATURE_CHIPS = ["Live Game", "Matches", "Chat", "In-game Bot", "Profiles", "Store", "MCP"];

export function heroNode(shot: Uint8Array, icon: Uint8Array, width: number, height: number): Node {
  const s = width / 1600;
  const frameWidth = Math.round(1320 * s);
  const chip = (label: string) =>
    text(label, {
      fontFamily: "Archivo",
      fontSize: `${15 * s}px`,
      fontWeight: 600,
      color: TOKEN.inkDim,
      paddingTop: `${6 * s}px`,
      paddingBottom: `${6 * s}px`,
      paddingLeft: `${13 * s}px`,
      paddingRight: `${13 * s}px`,
      borderRadius: `${999}px`,
      border: `1px solid ${TOKEN.border}`,
      backgroundColor: "rgba(255,255,255,0.03)",
    });
  return container({
    style: {
      display: "flex",
      flexDirection: "column",
      alignItems: "center",
      width: "100%",
      height: "100%",
      paddingTop: `${64 * s}px`,
      overflow: "hidden",
      ...backdrop(),
    },
    children: [
      container({
        style: { display: "flex", alignItems: "center", gap: `${18 * s}px` },
        children: [
          image({ src: icon, width: Math.round(64 * s), height: Math.round(64 * s) }),
          container({
            style: { display: "flex", alignItems: "baseline" },
            children: [
              text("VALO", { fontFamily: "Archivo", fontSize: `${64 * s}px`, fontWeight: 700, letterSpacing: `${-1 * s}px`, color: TOKEN.ink }),
              text("UTILS", { fontFamily: "Archivo", fontSize: `${64 * s}px`, fontWeight: 700, letterSpacing: `${-1 * s}px`, color: TOKEN.accentSelected }),
            ],
          }),
        ],
      }),
      text("Your VALORANT companion for Windows", {
        fontFamily: "Archivo",
        fontSize: `${24 * s}px`,
        fontWeight: 500,
        color: TOKEN.inkDim,
        marginTop: `${14 * s}px`,
      }),
      container({
        style: { display: "flex", flexWrap: "wrap", justifyContent: "center", gap: `${10 * s}px`, marginTop: `${26 * s}px`, maxWidth: `${1100 * s}px` },
        children: FEATURE_CHIPS.map(chip),
      }),
      container({
        style: { display: "flex", marginTop: `${44 * s}px` },
        // Cut off at the bottom edge: the app rises out of the banner.
        children: [windowFrame(shot, icon, frameWidth, height - Math.round(330 * s))],
      }),
    ],
  });
}

type Args = { shots: string; out: string };

export function parseArgs(argv: string[]): Args {
  let shots = "";
  let out = "assets/readme";
  for (let i = 0; i < argv.length; i += 2) {
    const [flag, value] = [argv[i], argv[i + 1]];
    if (value === undefined) throw new Error(`${flag} requires a value`);
    if (flag === "--shots") shots = value;
    else if (flag === "--out") out = value;
    else throw new Error(`Unknown argument ${flag}`);
  }
  if (!shots) throw new Error("Usage: bun run readme:images --shots <dir> [--out assets/readme]");
  return { shots, out };
}

async function main() {
  const root = process.cwd();
  const { shots, out } = parseArgs(Bun.argv.slice(2));
  const icon = new Uint8Array(readFileSync(join(root, "src-tauri/icons/128x128@2x.png")));
  const fonts = await googleFonts([{ name: "Archivo", weight: "400..700" }]);
  const target = resolve(root, out);
  mkdirSync(target, { recursive: true });

  const read = (name: ShotName) => {
    const path = resolve(root, shots, `${name}.png`);
    if (!existsSync(path)) throw new Error(`Missing screenshot ${path}`);
    return new Uint8Array(readFileSync(path));
  };

  const hero = { width: 1600, height: 1000 };
  const heroBytes = await render(heroNode(read("live"), icon, hero.width, hero.height), { ...hero, format: "webp", quality: 88, fonts });
  writeFileSync(join(target, "hero.webp"), heroBytes);
  console.log(`hero.webp ${(heroBytes.length / 1024).toFixed(0)} KB`);

  for (const name of SHOTS) {
    const size = featureSize(1600);
    const bytes = await render(featureNode(read(name), icon, size.width), { ...size, format: "webp", quality: 88, fonts });
    writeFileSync(join(target, `${name}.webp`), bytes);
    console.log(`${name}.webp ${(bytes.length / 1024).toFixed(0)} KB`);
  }
}

if (import.meta.main) {
  main().catch((error: unknown) => {
    console.error(error instanceof Error ? error.message : String(error));
    process.exitCode = 1;
  });
}
