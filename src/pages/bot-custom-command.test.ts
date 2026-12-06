import { describe, expect, test } from "bun:test";
import catalog from "@/shared/bot-template-variables.json";
import {
  CUSTOM_BOT_COMMAND_PRESETS,
  MAX_LIFECYCLE_COMMANDS_PER_EVENT,
  RESERVED_CUSTOM_TRIGGERS,
  canonicalCustomTrigger,
  channelsForCustomCommand,
  customPresetConflicts,
  lifecycleRuleError,
  normalizeCustomBotCommand,
  normalizeCustomBotCommands,
  starterPackAdditions,
} from "./bot-custom-command";

describe("custom bot command normalization", () => {
  test("old persisted entries default to command and enabled without changing valid behavior", () => {
    expect(
      normalizeCustomBotCommand({
        trigger: "eco",
        action: "send",
        channel: "team",
        language: "none",
        message: "Save this round",
        count: 5,
      }),
    ).toEqual({
      when: "command",
      enabled: true,
      queueScope: "all",
      trigger: "eco",
      action: "send",
      channel: "team",
      language: "none",
      message: "Save this round",
      count: 5,
    });
  });

  test("disabled state and lifecycle queueScope are preserved during normalization", () => {
    const normalized = normalizeCustomBotCommand({
      when: "onMatchEnd",
      enabled: false,
      queueScope: "competitive",
      channel: "all",
      message: "gg wp!",
    });
    expect(normalized.enabled).toBe(false);
    expect(normalized.queueScope).toBe("competitive");
    // Manual commands always stay on "all".
    expect(
      normalizeCustomBotCommand({ when: "command", queueScope: "competitive", trigger: ".hi" }).queueScope,
    ).toBe("all");
  });

  test("lifecycle entries always send with no trigger but keep their target", () => {
    expect(
      normalizeCustomBotCommand({
        when: "onMatchStart",
        trigger: "ignored",
        action: "tran",
        channel: "all",
        language: "ja",
        message: "{{map}}",
        count: 3,
      }),
    ).toEqual({
      when: "onMatchStart",
      enabled: true,
      queueScope: "all",
      trigger: "",
      action: "send",
      channel: "all",
      language: "ja",
      message: "{{map}}",
      count: 3,
    });
  });

  test("a lifecycle entry saved before targets existed still whispers", () => {
    // Rows written by earlier builds carry no channel at all. Defaulting them
    // the way a manual command defaults would start posting them to party.
    expect(
      normalizeCustomBotCommand({ when: "onMatchEnd", message: "gg" }).channel,
    ).toBe("direct");
  });

  test("invalid manual values use safe defaults and bounded counts", () => {
    const input = {
      when: "later",
      action: "unknown",
      channel: "somewhere",
      language: " ",
      message: 42,
      count: 99,
    } as never;
    expect(normalizeCustomBotCommand(input)).toEqual({
      when: "command",
      enabled: true,
      queueScope: "all",
      trigger: "",
      action: "send",
      channel: "party",
      language: "none",
      message: "",
      count: 10,
    });
  });

  test("translate history cannot retain a direct target", () => {
    expect(
      normalizeCustomBotCommand({
        when: "command",
        action: "tran",
        channel: "direct",
      }),
    ).toMatchObject({ action: "tran", channel: "party" });
  });

  test("direct is available only for manual send", () => {
    expect(channelsForCustomCommand("send")).toEqual(["direct", "party", "pregame", "team", "all"]);
    expect(channelsForCustomCommand("tran")).toEqual(["party", "pregame", "team", "all"]);
  });

  test("one lifecycle event keeps every entry saved against it", () => {
    const commands = normalizeCustomBotCommands([
      { when: "onPregame", message: "first" },
      { when: "onPregame", message: "second" },
      { when: "command", trigger: ".one" },
      { when: "command", trigger: ".two" },
    ]);
    expect(commands.map((command) => command.message)).toEqual(["first", "second", "", ""]);
    expect(commands.map((command) => command.trigger)).toEqual(["", "", ".one", ".two"]);
  });

  test("non-array persisted values normalize to an empty list", () => {
    expect(normalizeCustomBotCommands(undefined)).toEqual([]);
    expect(normalizeCustomBotCommands({} as never)).toEqual([]);
  });
});

describe("custom bot command guardrails and presets", () => {
  test("built-in quick and AI commands are reserved triggers", () => {
    for (const trigger of [".who", ".rr", ".last", ".met", ".ai", ".ask"]) {
      expect(RESERVED_CUSTOM_TRIGGERS.has(trigger), trigger).toBe(true);
    }
  });

  test("lifecycle guardrails allow 1 per channel per event up to the per-event limit", () => {
    const direct = normalizeCustomBotCommand({ when: "onMatchStart", channel: "direct", message: "a" });
    const all = normalizeCustomBotCommand({ when: "onMatchStart", channel: "all", message: "b" });
    const party = normalizeCustomBotCommand({ when: "onMatchStart", channel: "party", message: "c" });

    expect(lifecycleRuleError([direct], { when: "onMatchStart", channel: "direct" })).toBe("channelConflict");
    expect(lifecycleRuleError([direct], { when: "onMatchStart", channel: "all" })).toBeNull();
    expect(
      lifecycleRuleError([direct, all, party], { when: "onMatchStart", channel: "team" }),
    ).toBe("eventLimit");
    expect(MAX_LIFECYCLE_COMMANDS_PER_EVENT).toBe(3);
    expect(
      lifecycleRuleError([direct, all, party], { when: "onMatchEnd", channel: "all" }),
    ).toBeNull();
  });

  test("every preset normalizes cleanly, avoids reserved triggers, and uses only known {{variables}}", () => {
    const knownIds = new Set(catalog.map((item) => item.id));
    for (const preset of CUSTOM_BOT_COMMAND_PRESETS) {
      expect(normalizeCustomBotCommand(preset.command)).toEqual(preset.command);
      if (preset.command.when === "command") {
        expect(
          RESERVED_CUSTOM_TRIGGERS.has(canonicalCustomTrigger(preset.command.trigger)),
          preset.id,
        ).toBe(false);
      }
      const doubleBraces = [...preset.command.message.matchAll(/\{\{([a-z0-9_]+)\}\}/g)];
      for (const match of doubleBraces) {
        expect(knownIds.has(match[1]), `${preset.id}: unknown variable {{${match[1]}}}`).toBe(true);
      }
      const stripped = preset.command.message.replace(/\{\{[a-z0-9_]+\}\}/g, "");
      expect(stripped, `${preset.id}: stray brace`).not.toMatch(/[{}]/);
    }
  });

  test("presets do not conflict with each other so every preset can be added", () => {
    const added = [];
    for (const preset of CUSTOM_BOT_COMMAND_PRESETS) {
      expect(customPresetConflicts(added, preset.command), preset.id).toBe(false);
      added.push(preset.command);
      expect(customPresetConflicts(added, preset.command), preset.id).toBe(true);
    }
  });

  test("conflict detection matches slash/dot trigger variants and per-channel lifecycle slots", () => {
    const existing = [
      normalizeCustomBotCommand({ when: "command", trigger: "/scout", message: "hi" }),
      normalizeCustomBotCommand({ when: "onMatchStart", channel: "direct", message: "scout" }),
    ];
    const partyScout = CUSTOM_BOT_COMMAND_PRESETS.find((item) => item.id === "partyScout")!;
    const matchScout = CUSTOM_BOT_COMMAND_PRESETS.find((item) => item.id === "matchScout")!;
    const autoGlhf = CUSTOM_BOT_COMMAND_PRESETS.find((item) => item.id === "autoGlhf")!;

    expect(customPresetConflicts(existing, partyScout.command)).toBe(true);
    expect(customPresetConflicts(existing, matchScout.command)).toBe(true);
    // Different channel on the same lifecycle event is allowed.
    expect(customPresetConflicts(existing, autoGlhf.command)).toBe(false);
  });

  test("starter pack adds only non-conflicting starter presets", () => {
    const initial = starterPackAdditions([]);
    expect(initial).toHaveLength(4);
    expect(starterPackAdditions(initial)).toHaveLength(0);

    const partial = starterPackAdditions([
      normalizeCustomBotCommand({ when: "onMatchStart", channel: "direct", message: "custom" }),
    ]);
    expect(partial).toHaveLength(3);
  });
});
