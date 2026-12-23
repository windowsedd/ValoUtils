import type { ChatMessage, SavedSpeaker } from "@/types/chat";
import { nameReplacer } from "./chat-names";
import { isBlockArt } from "./chat-thread";

/** The backend refuses more than 20,000; the rest is room for the heading line. */
const MAX_TRANSCRIPT = 18_000;

const senderRoot = (sender: string) => sender.split("@")[0]!.toLowerCase();

/**
 * What the AI sees instead of Riot IDs: "You", "Enemy Yoru", "Ally Sage", with a
 * number when two players share a label or the agent isn't known.
 */
export const chatSpeakerLabels = (
  messages: readonly ChatMessage[],
  speakers: readonly SavedSpeaker[],
  agentName: (agentId: string) => string,
): Map<string, string> => {
  const labels = new Map<string, string>();
  const used = new Map<string, number>();
  for (const message of messages) {
    const id = senderRoot(message.sender);
    if (labels.has(id)) continue;
    if (message.isSelf) {
      labels.set(id, "You");
      continue;
    }
    const speaker = speakers.find((entry) => entry.puuid === id);
    const side = speaker?.ally === undefined ? "Player" : speaker.ally ? "Ally" : "Enemy";
    const agent = speaker?.agentId ? agentName(speaker.agentId) : "";
    const label = [side, agent].filter(Boolean).join(" ");
    const count = (used.get(label) ?? 0) + 1;
    used.set(label, count);
    labels.set(id, agent && count === 1 ? label : `${label} ${count}`);
  }
  return labels;
};

/**
 * One line per message for the AI summary, newest lines kept when it is too
 * long. Riot IDs and PUUIDs never go in: speakers are labelled, and their names
 * (and your party's) typed in chat are swapped for labels.
 */
export const buildChatTranscript = (
  messages: readonly ChatMessage[],
  speakers: readonly SavedSpeaker[],
  agentName: (agentId: string) => string,
  match: string,
): string => {
  const labels = chatSpeakerLabels(messages, speakers, agentName);
  const replaceNames = nameReplacer(
    speakers.map((speaker) => ({ name: speaker.name, label: labels.get(speaker.puuid) ?? "a player" })),
  );
  const lines = messages.map((message) => {
    const round = message.round;
    const when =
      round?.phase === "pregame"
        ? "[Agent select] "
        : round?.round
          ? `[Round ${round.round}${round.allyScore == null || round.enemyScore == null ? "" : `, ${round.allyScore}-${round.enemyScore}`}] `
          : "";
    const body = isBlockArt(message.body)
      ? "(block letter art)"
      : replaceNames(message.body.replace(/\s+/g, " ").trim());
    return `${when}${labels.get(senderRoot(message.sender))}: ${body}`;
  });
  let size = 0;
  let from = lines.length;
  while (from > 0 && size + lines[from - 1]!.length + 1 <= MAX_TRANSCRIPT) size += lines[--from]!.length + 1;
  return [match, ...(from > 0 ? ["(earlier messages left out)"] : []), ...lines.slice(from)].filter(Boolean).join("\n");
};
