/** A player whose name should not appear, and what to write instead. */
export type NamedPlayer = { name: string; label: string };

const escapeRegex = (text: string) => text.replace(/[\\^$.*+?()[\]{}|/]/g, "\\$&");

/** Latin names and numbers must match as whole words; CJK is written without spaces, so it can't. */
const WORD = "[\\p{Script=Latin}\\p{N}_]";
const startsWord = (text: string) => (new RegExp(`^${WORD}`, "u").test(text) ? `(?<!${WORD})` : "");
const endsWord = (text: string) => (new RegExp(`${WORD}$`, "u").test(text) ? `(?!${WORD})` : "");

/**
 * Swaps typed player names for their labels: "Name#TAG" or just "Name", in any
 * case and with or without the name's spaces. Nicknames can't be recognised.
 */
export const nameReplacer = (players: readonly NamedPlayer[]): ((text: string) => string) => {
  const known = players
    .map(({ name, label }) => {
      const hash = name.lastIndexOf("#");
      return { game: (hash < 0 ? name : name.slice(0, hash)).trim(), tag: hash < 0 ? "" : name.slice(hash + 1).trim(), label };
    })
    .filter(({ game }) => game)
    // Longest first, so "Maple Leaf" isn't read as "Maple".
    .sort((a, b) => b.game.length - a.game.length);
  if (known.length === 0) return (text) => text;
  const patterns = known.map(({ game, tag }) => {
    const base = startsWord(game) + game.split(/\s+/).map(escapeRegex).join("\\s*");
    const full = tag ? `${base}\\s*#\\s*${escapeRegex(tag)}${endsWord(tag)}` : "";
    // One letter alone is a word more often than a name.
    const alone = [...game].length > 1 ? base + endsWord(game) : "";
    return `(${[full, alone].filter(Boolean).join("|") || "(?!)"})`;
  });
  const pattern = new RegExp(patterns.join("|"), "giu");
  return (text) =>
    text.replace(pattern, (match, ...groups: unknown[]) => {
      const index = groups.slice(0, known.length).findIndex((group) => group !== undefined);
      return known[index]?.label ?? match;
    });
};
