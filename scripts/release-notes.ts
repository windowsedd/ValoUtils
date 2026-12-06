/**
 * Writes the GitHub Release notes for a tag (also the update notes in
 * latest.json, which tauri-action fills from the release body).
 *
 * - A hand-written `release-notes/<tag>.md` wins: that is where the readable,
 *   player-facing notes live (see release-notes/v1.0.18.md).
 * - Without one, the notes are built from the commits since the previous
 *   stable tag: each commit's title, with the bullet points of its message
 *   nested under it, grouped by the headings the message uses ("UI",
 *   "Backend", ...). Release-version bumps and merge commits are left out.
 * - Every release ends with how to update and a full-changelog link.
 *
 * Usage:
 *   bun scripts/release-notes.ts v1.0.18          notes for a stable tag
 *   bun scripts/release-notes.ts --beta <commit>  notes for a beta build
 */
import { execFileSync } from "node:child_process";
import { existsSync, readFileSync } from "node:fs";
import { join } from "node:path";

export const REPO_URL = "https://github.com/windowsedd/ValoUtils";

export type Commit = { sha: string; subject: string; body: string };

/** `git log` output with fields split by \x1f and records by \x1e. */
export function parseCommits(raw: string): Commit[] {
  return raw
    .split("\x1e")
    .map((record) => record.trim())
    .filter(Boolean)
    .map((record) => {
      const [sha = "", subject = "", body = ""] = record.split("\x1f");
      return { sha: sha.trim(), subject: subject.trim(), body: body.trim() };
    })
    .filter((commit) => commit.sha && !isHousekeeping(commit.subject));
}

/** Version bumps and merges say nothing a player needs. */
export function isHousekeeping(subject: string) {
  return /^chore\(release\)/i.test(subject) || /^Merge (branch|pull request|remote-tracking)/i.test(subject);
}

/** Groups a commit message's bullets under the plain headings it uses. */
export function messageSections(body: string): { heading: string; bullets: string[] }[] {
  const sections: { heading: string; bullets: string[] }[] = [];
  let current: { heading: string; bullets: string[] } | null = null;
  for (const rawLine of body.split(/\r?\n/)) {
    const line = rawLine.trimEnd();
    if (!line.trim() || /^(Co-Authored-By|Signed-off-by):/i.test(line.trim())) continue;
    const bullet = line.match(/^\s*[-*]\s+(.*)$/);
    if (bullet) {
      if (!current) {
        current = { heading: "", bullets: [] };
        sections.push(current);
      }
      current.bullets.push(bullet[1]);
    } else if (/^\s{2,}\S/.test(line) && current?.bullets.length) {
      // A wrapped bullet continues the previous one.
      current.bullets[current.bullets.length - 1] += ` ${line.trim()}`;
    } else if (!/^\s/.test(line) && line.length <= 40 && !/[.:]$/.test(line)) {
      current = { heading: line.trim(), bullets: [] };
      sections.push(current);
    }
  }
  return sections.filter((section) => section.bullets.length > 0);
}

/** The commits as Markdown, grouped by the headings their messages use. */
export function commitsMarkdown(commits: Commit[]): string {
  if (commits.length === 0) return "_No changes since the previous release._";
  const grouped = new Map<string, string[]>();
  const add = (heading: string, line: string) => {
    const key = heading || "Changes";
    grouped.set(key, [...(grouped.get(key) ?? []), line]);
  };
  for (const commit of commits) {
    const sections = messageSections(commit.body);
    if (sections.length === 0) {
      add("Changes", `- ${commit.subject} (${commit.sha.slice(0, 7)})`);
      continue;
    }
    for (const section of sections) {
      for (const bullet of section.bullets) add(section.heading, `- ${bullet}`);
    }
  }
  return [...grouped.entries()].map(([heading, lines]) => `### ${heading}\n${lines.join("\n")}`).join("\n\n");
}

export function footer(tag: string, previous: string | null) {
  const lines = [
    "---",
    "**Updating:** ValoUtils updates itself (About → Auto-update). Or download `ValoUtils_*_x64-setup.exe` below.",
  ];
  if (previous) lines.push(`**Full changelog:** ${REPO_URL}/compare/${previous}...${tag}`);
  // Blank lines between, or GitHub runs the two lines into one paragraph.
  return lines.join("\n\n");
}

export function stableNotes(tag: string, previous: string | null, commits: Commit[], handWritten: string | null) {
  const body = handWritten?.trim() || `## ValoUtils ${tag}\n\n${commitsMarkdown(commits)}`;
  return `${body}\n\n${footer(tag, previous)}\n`;
}

export function betaNotes(commit: string, previous: string | null, commits: Commit[]) {
  const since = previous ? ` since ${previous}` : "";
  return [
    `Beta build from \`${commit.slice(0, 7)}\`. Turn on **About → Beta updates** to get these automatically; it moves back to stable at the next release.`,
    "",
    `## What's new${since}`,
    "",
    commitsMarkdown(commits),
    "",
    previous ? `**Full changelog:** ${REPO_URL}/compare/${previous}...${commit}` : "",
  ]
    .join("\n")
    .trim()
    .concat("\n");
}

function git(args: string[]) {
  return execFileSync("git", args, { encoding: "utf8" });
}

/** The newest stable tag before `ref` (never the rolling `beta` tag). */
function previousStableTag(ref: string): string | null {
  try {
    return git(["describe", "--tags", "--abbrev=0", "--match", "v[0-9]*", `${ref}^`]).trim() || null;
  } catch {
    return null;
  }
}

function commitsBetween(previous: string | null, ref: string): Commit[] {
  const range = previous ? `${previous}..${ref}` : ref;
  return parseCommits(git(["log", "--no-merges", "--format=%H%x1f%s%x1f%b%x1e", range]));
}

function main() {
  const args = Bun.argv.slice(2);
  if (args[0] === "--beta") {
    const commit = git(["rev-parse", args[1] ?? "HEAD"]).trim();
    const previous = previousStableTag(commit);
    process.stdout.write(betaNotes(commit, previous, commitsBetween(previous, commit)));
    return;
  }
  const tag = args[0];
  if (!tag) throw new Error("Usage: bun scripts/release-notes.ts <tag> | --beta <commit>");
  const previous = previousStableTag(tag);
  const file = join(process.cwd(), "release-notes", `${tag}.md`);
  const handWritten = existsSync(file) ? readFileSync(file, "utf8") : null;
  process.stdout.write(stableNotes(tag, previous, commitsBetween(previous, tag), handWritten));
}

if (import.meta.main) {
  try {
    main();
  } catch (error) {
    console.error(error instanceof Error ? error.message : String(error));
    process.exitCode = 1;
  }
}
