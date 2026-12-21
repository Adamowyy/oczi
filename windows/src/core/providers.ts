// mirrors the Rust provider table, which validates what this window offers

import type { TextKey } from "./i18n";

export interface ChatProvider {
  /** Stored in `settings.provider` */
  id: string;
  /** Brand name, not an i18n key */
  label: string;
  /** Credential Manager entry name */
  key: string;
  /** Shown as the field placeholder */
  placeholder: string;
  /** Where the user gets a key */
  keyUrl: string;
  /** Offer order, the first is the provider's default */
  models: [string, string][];
  /** Bracket note in the picker, for what costs nothing */
  note?: TextKey;
}

export const CHAT_PROVIDERS: ChatProvider[] = [
  {
    id: "deepseek",
    label: "DeepSeek",
    key: "deepseek-api-key",
    placeholder: "sk-…",
    keyUrl: "https://platform.deepseek.com/api_keys",
    models: [["deepseek-flash", "DeepSeek Flash"]],
  },
  {
    id: "gemini",
    label: "Gemini",
    key: "gemini-api-key",
    placeholder: "AIza…",
    keyUrl: "https://aistudio.google.com/apikey",
    models: [
      ["gemini-3.5-flash-lite", "Gemini 3.5 Flash Lite"],
      ["gemini-3.1-flash-lite", "Gemini 3.1 Flash Lite"],
    ],
    note: "set.freeTier",
  },
  {
    id: "claude",
    label: "Claude",
    key: "claude-api-key",
    placeholder: "sk-ant…",
    keyUrl: "https://platform.claude.com/keys/api-keys",
    models: [
      ["claude-sonnet-5-5", "Claude Sonnet 5.5"],
      ["claude-haiku-5-5", "Claude Haiku 5.5"],
    ],
  },
];

/** Falls back to the first provider, same as `providers::get` */
export function chatProvider(id: string): ChatProvider {
  return CHAT_PROVIDERS.find((provider) => provider.id === id) ?? CHAT_PROVIDERS[0];
}

/** Credential entry name for `secretPresent` / `secretSet` */
export function chatKeyFor(id: string): string {
  return chatProvider(id).key;
}

/** Name shown to the user */
export function chatLabel(id: string): string {
  return chatProvider(id).label;
}
