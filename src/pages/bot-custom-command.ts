export const CUSTOM_COMMAND_WHENS = ["command", "onPregame", "onMatchStart", "onMatchEnd"] as const;
export const CUSTOM_COMMAND_QUEUE_SCOPES = ["all", "standard", "competitive"] as const;

export type CustomCommandWhen = (typeof CUSTOM_COMMAND_WHENS)[number];
export type CustomCommandQueueScope = (typeof CUSTOM_COMMAND_QUEUE_SCOPES)[number];
export type CustomCommandAction = "send" | "tran";
export type CustomCommandChannel = "direct" | "party" | "pregame" | "team" | "all";

export const MAX_LIFECYCLE_COMMANDS_PER_EVENT = 3;

export interface CustomBotCommand {
  when: CustomCommandWhen;
  enabled: boolean;
  queueScope: CustomCommandQueueScope;
  trigger: string;
  action: CustomCommandAction;
  channel: CustomCommandChannel;
  language: string;
  message: string;
  count: number;
}

export const RESERVED_CUSTOM_TRIGGERS = new Set([
  ".send",
  ".tran",
  ".translate",
  ".dodge",
  ".ascii",
  ".party",
  ".code",
  ".help",
  ".ai",
  ".ask",
  ".who",
  ".rr",
  ".last",
  ".met",
  "$online",
  "$offline",
  "$mobile",
  "$enable",
  "$disable",
  "$status",
  "$help",
]);

const ACTIONS: readonly CustomCommandAction[] = ["send", "tran"];
const CHANNELS: readonly CustomCommandChannel[] = ["direct", "party", "pregame", "team", "all"];
const GROUP_CHANNELS: readonly CustomCommandChannel[] = ["party", "pregame", "team", "all"];

export const channelsForCustomCommand = (
  action: CustomCommandAction,
): readonly CustomCommandChannel[] => (action === "send" ? CHANNELS : GROUP_CHANNELS);

export const isLifecycleWhen = (
  when: CustomCommandWhen,
): when is Exclude<CustomCommandWhen, "command"> => when !== "command";

export const canonicalCustomTrigger = (value: string) => {
  const trimmed = value.trim().toLowerCase();
  if (!trimmed) return "";
  if (trimmed.startsWith("/")) return `.${trimmed.slice(1)}`;
  return trimmed.startsWith(".") || trimmed.startsWith("$") ? trimmed : `.${trimmed}`;
};

const isWhen = (value: unknown): value is CustomCommandWhen =>
  typeof value === "string" && CUSTOM_COMMAND_WHENS.includes(value as CustomCommandWhen);

const isQueueScope = (value: unknown): value is CustomCommandQueueScope =>
  typeof value === "string" && CUSTOM_COMMAND_QUEUE_SCOPES.includes(value as CustomCommandQueueScope);

const isAction = (value: unknown): value is CustomCommandAction =>
  typeof value === "string" && ACTIONS.includes(value as CustomCommandAction);

const isChannel = (value: unknown): value is CustomCommandChannel =>
  typeof value === "string" && CHANNELS.includes(value as CustomCommandChannel);

export const normalizeCustomBotCommand = (
  value: Partial<CustomBotCommand> | null | undefined,
): CustomBotCommand => {
  const when = isWhen(value?.when) ? value.when : "command";
  const enabled = value?.enabled !== false;
  const queueScope = isLifecycleWhen(when) && isQueueScope(value?.queueScope) ? value.queueScope : "all";
  const action = isAction(value?.action) ? value.action : "send";
  const rawChannel = isChannel(value?.channel) ? value.channel : "party";
  const count = Math.min(10, Math.max(1, Math.trunc(Number(value?.count) || 1)));
  const normalized = {
    when,
    enabled,
    queueScope,
    trigger: typeof value?.trigger === "string" ? value.trigger : "",
    action,
    channel: action === "tran" && rawChannel === "direct" ? "party" : rawChannel,
    language:
      typeof value?.language === "string" && value.language.trim() ? value.language.trim() : "none",
    message: typeof value?.message === "string" ? value.message : "",
    count,
  } satisfies CustomBotCommand;

  // A lifecycle row has no trigger and can only send, but it does pick a
  // destination: "direct" whispers you through Dummy Bot, the group channels
  // post into the room. Rows saved before group destinations existed have no
  // channel of their own, so an absent one still resolves to "direct".
  return isLifecycleWhen(when)
    ? {
        ...normalized,
        trigger: "",
        action: "send",
        channel: isChannel(value?.channel) ? value.channel : "direct",
      }
    : normalized;
};

/** An event may carry several messages, so nothing is deduplicated here: two
 *  rows on match end are two rows, and they fire in the order they are saved. */
export const normalizeCustomBotCommands = (value: unknown): CustomBotCommand[] =>
  Array.isArray(value)
    ? value.map((item) =>
        normalizeCustomBotCommand(
          item && typeof item === "object" ? (item as Partial<CustomBotCommand>) : undefined,
        ),
      )
    : [];

export type LifecycleRuleError = "channelConflict" | "eventLimit" | null;

/** Guardrail for lifecycle events: at most 1 rule per target channel per event
 *  and at most 3 rules total per event to prevent accidental room spam. */
export const lifecycleRuleError = (
  existing: readonly CustomBotCommand[],
  candidate: Pick<CustomBotCommand, "when" | "channel">,
): LifecycleRuleError => {
  if (!isLifecycleWhen(candidate.when)) return null;
  const sameEvent = existing.filter((item) => item.when === candidate.when);
  if (sameEvent.some((item) => item.channel === candidate.channel)) {
    return "channelConflict";
  }
  if (sameEvent.length >= MAX_LIFECYCLE_COMMANDS_PER_EVENT) {
    return "eventLimit";
  }
  return null;
};

export const CUSTOM_BOT_PRESET_IDS = [
  "pregameScout",
  "matchScout",
  "autoGlhf",
  "autoGg",
  "partyScout",
  "enemyComp",
  "nt",
  "tranTeam",
  "tranAll",
  "myStats",
] as const;

export type CustomBotPresetId = (typeof CUSTOM_BOT_PRESET_IDS)[number];

export interface CustomBotCommandPreset {
  id: CustomBotPresetId;
  command: CustomBotCommand;
}

export const STARTER_PRESET_IDS: readonly CustomBotPresetId[] = [
  "pregameScout",
  "matchScout",
  "tranTeam",
  "myStats",
];

export const CUSTOM_BOT_COMMAND_PRESETS: readonly CustomBotCommandPreset[] = [
  {
    id: "pregameScout",
    command: {
      when: "onPregame",
      enabled: true,
      queueScope: "standard",
      trigger: "",
      action: "send",
      channel: "direct",
      language: "none",
      message:
        "{{map}} ({{server_name}}) - {{mode}} || Ally avg {{ally_team_rank}} (pk {{ally_team_peak_rank}}, KD {{ally_team_kd}}, WR {{ally_team_win_rate}}) | Stacks: {{ally_parties}} || {{ally_team_roster}}",
      count: 1,
    },
  },
  {
    id: "matchScout",
    command: {
      when: "onMatchStart",
      enabled: true,
      queueScope: "standard",
      trigger: "",
      action: "send",
      channel: "direct",
      language: "none",
      message:
        "{{map}} ({{server_name}}) - {{mode}} || Ally avg {{ally_team_rank}} (KD {{ally_team_kd}}, WR {{ally_team_win_rate}}) vs Enemy avg {{enemy_team_rank}} (pk {{enemy_team_peak_rank}}, KD {{enemy_team_kd}}, ACS {{enemy_team_acs}}, WR {{enemy_team_win_rate}}) || Sweaty enemies: {{enemy_sweaty}} | Stacks: {{enemy_parties}} || {{enemy_team_roster}}",
      count: 1,
    },
  },
  {
    id: "autoGlhf",
    command: {
      when: "onMatchStart",
      enabled: true,
      queueScope: "standard",
      trigger: "",
      action: "send",
      channel: "all",
      language: "none",
      message: "gl hf!",
      count: 1,
    },
  },
  {
    id: "autoGg",
    command: {
      when: "onMatchEnd",
      enabled: true,
      queueScope: "standard",
      trigger: "",
      action: "send",
      channel: "all",
      language: "none",
      message: "gg wp!",
      count: 1,
    },
  },
  {
    id: "partyScout",
    command: {
      when: "command",
      enabled: true,
      queueScope: "all",
      trigger: ".scout",
      action: "send",
      channel: "party",
      language: "none",
      message:
        "Enemy avg {{enemy_team_rank}} (KD {{enemy_team_kd}}, ACS {{enemy_team_acs}}, WR {{enemy_team_win_rate}})",
      count: 1,
    },
  },
  {
    id: "enemyComp",
    command: {
      when: "command",
      enabled: true,
      queueScope: "all",
      trigger: ".comp",
      action: "send",
      channel: "direct",
      language: "none",
      message:
        "{{map}} | Sweaty: {{enemy_sweaty}} | Stacks: {{enemy_parties}} || {{enemy_team_roster}}",
      count: 1,
    },
  },
  {
    id: "nt",
    command: {
      when: "command",
      enabled: true,
      queueScope: "all",
      trigger: ".nt",
      action: "send",
      channel: "team",
      language: "none",
      message: "nt! we got next",
      count: 1,
    },
  },
  {
    id: "tranTeam",
    command: {
      when: "command",
      enabled: true,
      queueScope: "all",
      trigger: ".t5",
      action: "tran",
      channel: "team",
      language: "none",
      message: "",
      count: 5,
    },
  },
  {
    id: "tranAll",
    command: {
      when: "command",
      enabled: true,
      queueScope: "all",
      trigger: ".a5",
      action: "tran",
      channel: "all",
      language: "none",
      message: "",
      count: 5,
    },
  },
  {
    id: "myStats",
    command: {
      when: "command",
      enabled: true,
      queueScope: "all",
      trigger: ".me",
      action: "send",
      channel: "direct",
      language: "none",
      message:
        "{{my_name}} ({{my_agent}}) | {{my_rank}} ({{my_rr}} RR) | KD {{my_kd}} | ACS {{my_acs}} | WR {{my_win_rate}}",
      count: 1,
    },
  },
];

export const customPresetConflicts = (
  existing: readonly CustomBotCommand[],
  preset: CustomBotCommand,
): boolean => {
  if (isLifecycleWhen(preset.when)) {
    return lifecycleRuleError(existing, preset) !== null;
  }
  const target = canonicalCustomTrigger(preset.trigger);
  return existing.some(
    (item) => item.when === "command" && canonicalCustomTrigger(item.trigger) === target,
  );
};

/** Returns the non-conflicting starter pack commands that can be appended right now. */
export const starterPackAdditions = (
  existing: readonly CustomBotCommand[],
): CustomBotCommand[] => {
  const combined = [...existing];
  const added: CustomBotCommand[] = [];
  for (const id of STARTER_PRESET_IDS) {
    const preset = CUSTOM_BOT_COMMAND_PRESETS.find((item) => item.id === id);
    if (!preset) continue;
    if (customPresetConflicts(combined, preset.command)) continue;
    const normalized = normalizeCustomBotCommand(preset.command);
    combined.push(normalized);
    added.push(normalized);
  }
  return added;
};
