import { expect, test } from "bun:test";
import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { betaNotes, commitsMarkdown, messageSections, parseCommits, stableNotes } from "./release-notes";

const record = (sha: string, subject: string, body = "") => `${sha}\x1f${subject}\x1f${body}\x1e`;

test("parses git log records and drops version bumps and merges", () => {
  const commits = parseCommits(
    record("a1", "chore(release): v1.0.18") + record("b2", "Merge branch 'x'") + record("c3", "Fix the tray menu", "body"),
  );
  expect(commits).toEqual([{ sha: "c3", subject: "Fix the tray menu", body: "body" }]);
});

test("groups a message's bullets under its headings and joins wrapped lines", () => {
  const body = ["UI", "- Live Game: banner with the countdown", "  and lock badges", "", "Backend", "- matches.db", "", "Co-Authored-By: Someone <x@y>"].join("\n");
  expect(messageSections(body)).toEqual([
    { heading: "UI", bullets: ["Live Game: banner with the countdown and lock badges"] },
    { heading: "Backend", bullets: ["matches.db"] },
  ]);
});

test("commits without bullets are listed by title with a short hash", () => {
  const markdown = commitsMarkdown([{ sha: "abcdef1234", subject: "Fix the tray menu", body: "" }]);
  expect(markdown).toBe("### Changes\n- Fix the tray menu (abcdef1)");
});

test("hand-written notes win and every release gets the update footer", () => {
  const notes = stableNotes("v1.0.18", "v1.0.17", [{ sha: "a", subject: "x", body: "" }], "## Hand written\n- Thing\n");
  expect(notes).toStartWith("## Hand written");
  expect(notes).not.toContain("### Changes");
  expect(notes).toContain("About → Auto-update");
  expect(notes).toContain("/compare/v1.0.17...v1.0.18");
});

test("without a notes file the commits become the notes", () => {
  const notes = stableNotes("v1.0.19", "v1.0.18", [{ sha: "a", subject: "x", body: "Fixes\n- Tray menu opens again" }], null);
  expect(notes).toContain("## ValoUtils v1.0.19");
  expect(notes).toContain("### Fixes\n- Tray menu opens again");
});

test("beta notes say where the switch is and what changed since stable", () => {
  const notes = betaNotes("0123456789", "v1.0.18", [{ sha: "a", subject: "Fix the tray", body: "" }]);
  expect(notes).toContain("About → Beta updates");
  expect(notes).toContain("## What's new since v1.0.18");
  expect(notes).toContain("`0123456`");
});

test("both workflows take their release body from the notes script", () => {
  const read = (name: string) => readFileSync(resolve(import.meta.dir, "..", ".github", "workflows", name), "utf8");
  for (const name of ["build.yml", "beta.yml"]) {
    const workflow = read(name);
    expect(workflow).toContain("scripts/release-notes.ts");
    expect(workflow).toContain("releaseBody: ${{ steps.notes.outputs.body }}");
    expect(workflow).toContain("fetch-depth: 0");
  }
});
