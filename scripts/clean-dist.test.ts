import { afterEach, expect, test } from "bun:test";
import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { cleanDist } from "./clean-dist";

const root = mkdtempSync(join(tmpdir(), "valoutils-clean-dist-"));
afterEach(() => rmSync(root, { recursive: true, force: true }));

test("removes old files at every level, keeps folders and leaves the rest of the project alone", () => {
  const dist = join(root, "dist");
  mkdirSync(join(dist, "assets", "deep"), { recursive: true });
  for (const file of ["index.html", "assets/index-old.js", "assets/deep/a.png"]) writeFileSync(join(dist, file), "x");
  writeFileSync(join(root, "package.json"), "{}");

  expect(cleanDist(dist)).toEqual({ removed: 3, failed: [] });
  expect(existsSync(join(dist, "index.html"))).toBe(false);
  expect(existsSync(join(dist, "assets", "deep"))).toBe(true);
  expect(existsSync(join(root, "package.json"))).toBe(true);
});

test("does nothing before the first build", () => {
  expect(cleanDist(join(root, "missing"))).toEqual({ removed: 0, failed: [] });
});

test("installer builds clean dist right before Vite writes to it", () => {
  const read = (path: string) => JSON.parse(readFileSync(join(import.meta.dir, "..", path), "utf8"));
  expect(read("package.json").scripts["build:vite"]).toContain("bun scripts/clean-dist.ts && vite build");
  expect(read("src-tauri/tauri.conf.json").build.beforeBuildCommand).toBe("bun run build:vite");
});
