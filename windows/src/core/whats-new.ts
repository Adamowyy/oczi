// versions that show a card once, text from the i18n tables

import type { TextKey } from "./i18n";

const NEWS: Record<string, TextKey> = {
  "0.1.4": "news.0.1.4",
  "0.1.6": "news.0.1.6",
  "0.1.7": "news.0.1.7",
  "0.2.0": "news.0.2.0",
  "0.4.2": "news.0.4.2",
  "0.4.1": "news.0.4.1",
  "0.4.0": "news.0.4.0",
  "0.5.1": "news.0.5.1",
  "0.6.0": "news.0.6.0",
  "0.6.1": "news.0.6.1",
  "0.6.2": "news.0.6.2",
  "0.6.3": "news.0.6.3",
  "0.6.4": "news.0.6.4",
  "0.6.5": "news.0.6.5",
  "0.6.6": "news.0.6.6",
  "0.6.7": "news.0.6.7",
  "0.6.8": "news.0.6.8",
  "0.6.10": "news.0.6.10",
  "0.6.9": "news.0.6.9",
  "0.5.17": "news.0.5.17",
};

/** Body for a version, null when there is nothing to say */
export function newsKey(version: string): TextKey | null {
  return NEWS[version] ?? null;
}
