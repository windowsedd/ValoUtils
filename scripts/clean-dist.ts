import { existsSync, readdirSync, rmSync } from "node:fs";
import { join } from "node:path";

/**
 * Deletes every file in the build output but keeps the folders. Vite's own
 * emptyOutDir deletes and recreates them, which fails with EPERM on exFAT while
 * another program has one open. Without this, each build's hashed files stay in
 * dist/ and get packed into the installer.
 *
 * A file that can't be deleted is returned instead of failing the build: it only
 * makes the installer bigger, and Vite overwrites it if it is still used.
 */
export function cleanDist(dist: string) {
  const result = { removed: 0, failed: [] as string[] };
  if (!existsSync(dist)) return result;
  for (const entry of readdirSync(dist, { recursive: true, withFileTypes: true })) {
    if (entry.isDirectory()) continue;
    const path = join(entry.parentPath, entry.name);
    try {
      rmSync(path);
      result.removed += 1;
    } catch {
      result.failed.push(path);
    }
  }
  return result;
}

if (import.meta.main) {
  const { removed, failed } = cleanDist(join(import.meta.dir, "..", "dist"));
  console.log(`Removed ${removed} old file${removed === 1 ? "" : "s"} from dist/`);
  for (const path of failed) console.warn(`Could not delete ${path}; it may end up in the installer.`);
}
