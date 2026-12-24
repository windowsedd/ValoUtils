import { invoke } from "@tauri-apps/api/core";
import { useEffect, useState } from "react";
import { reportIpcError } from "./ipc";

export type AiProvider = "none" | "anthropic" | "openai" | "gemini" | "compatible";
export type ReasoningEffort = "none" | "minimal" | "low" | "medium" | "high" | "xhigh" | "max";
/** Features that can have their own effort (`AiConfig::effort_for` in ai/mod.rs). */
export const AI_EFFORT_FEATURES = ["translation", "bot", "summary"] as const;
export type AiEffortFeature = (typeof AI_EFFORT_FEATURES)[number];
export type AiProviderSettings = {
  apiKey: string;
  model: string;
  baseUrl?: string;
  /** Empty or missing leaves the model at its own default. */
  reasoningEffort?: ReasoningEffort | "";
  /** Features with their own effort; missing follows `reasoningEffort`, "auto" is the model's default. */
  featureEfforts?: Partial<Record<AiEffortFeature, ReasoningEffort | "auto" | "">>;
  /** Compatible endpoints only; empty sends ValoUtils/<version>. */
  userAgent?: string;
};
/** Levels each provider has (same list as `ReasoningEffort::parse` in ai/mod.rs); a model may support fewer. */
export const AI_EFFORTS: Record<Exclude<AiProvider, "none">, readonly ReasoningEffort[]> = {
  anthropic: ["low", "medium", "high", "xhigh", "max"],
  openai: ["none", "minimal", "low", "medium", "high", "xhigh"],
  gemini: ["minimal", "low", "medium", "high", "xhigh"],
  compatible: ["none", "minimal", "low", "medium", "high", "xhigh", "max"],
};
export type AiSettings = {
  aiProvider: AiProvider;
  aiProviders: Partial<Record<Exclude<AiProvider, "none">, AiProviderSettings>>;
};
export const AI_DEFAULT_MODELS = {
  anthropic: "claude-sonnet-5-5",
  openai: "gpt-5-mini",
  gemini: "gemini-2.5-flash",
  compatible: "",
};
export function isAiConfigured(config: Partial<AiSettings>): boolean {
  const kind = config.aiProvider;
  if (!kind || kind === "none" || !(kind in AI_DEFAULT_MODELS)) return false;
  const settings = config.aiProviders?.[kind];
  if (!settings) return false;
  return kind === "compatible"
    ? !!settings.model?.trim() && !!settings.baseUrl?.trim()
    : !!settings.apiKey?.trim();
}
export function useAiConfigured(): boolean {
  const [configured, setConfigured] = useState(false);
  useEffect(() => {
    let active = true;
    let generation = 0;
    const refresh = () => {
      const current = ++generation;
      invoke<AiSettings>("config_get_all")
        .then((config) => {
          if (active && current === generation) setConfigured(isAiConfigured(config));
        })
        .catch((error) => {
          if (active && current === generation) {
            setConfigured(false);
            reportIpcError(error);
          }
        });
    };
    refresh();
    window.addEventListener("valoutils:config-changed", refresh);
    return () => {
      active = false;
      window.removeEventListener("valoutils:config-changed", refresh);
    };
  }, []);
  return configured;
}
/** The app language as the AI prompts name it. */
export const aiLanguage = (language: string) =>
  language.startsWith("ko") ? "Korean" : language.startsWith("zh") ? "Traditional Chinese" : "English";

export type AiReply = {
  success: boolean;
  text?: string;
  provider?: string;
  model?: string;
  /** `ai_test`: chosen reasoning efforts the model refused. */
  refusedEfforts?: ReasoningEffort[];
  error?: string;
  code?: string;
};
