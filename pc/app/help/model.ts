// The shape of the documentation bundle written by pc/scripts/help.mjs (npm run help).
// Android reads the same file with help/HelpModel.kt.

import type { HelpIndex } from "./search";

/** A run of text. `to` is a link target: topic:<id>[#heading], host:<path>, android:<target>, https://… */
export type Span = { t: string; b?: 1; i?: 1; c?: 1; to?: string };

export type Block =
  | { k: "h"; l: 2 | 3; id: string; s: Span[] }
  | { k: "p"; s: Span[] }
  | { k: "ul" | "ol"; items: Span[][] }
  | { k: "table"; head: Span[][]; rows: Span[][][] }
  | { k: "note"; tone: "note" | "warning"; s: Span[] }
  | { k: "code"; text: string };

export type Platforms = "android" | "host" | "both";

export type Topic = {
  id: string;
  title: string;
  section: string;
  order: number;
  keywords: string[];
  platforms: Platforms;
  /** "Open related setting" targets from the front matter. */
  links: { to: string; label: string }[];
  blocks: Block[];
};

export type HelpBundle = {
  version: number;
  sections: string[];
  topics: Topic[];
  index: HelpIndex;
};

/** The platform filter of the Help view. */
export type PlatformFilter = "all" | "host" | "android";

/** True when a topic belongs under the given filter; topics for both always do. */
export const topicMatches = (topic: Topic, filter: PlatformFilter): boolean =>
  filter === "all" || topic.platforms === "both" || topic.platforms === filter;

/** `#pen/side-button` → { topic: "pen", anchor: "side-button" }. */
export function parseHash(hash: string): { topic: string; anchor: string } | null {
  const text = decodeURIComponent(hash.replace(/^#/, ""));
  if (!text) return null;
  const slash = text.indexOf("/");
  return slash < 0 ? { topic: text, anchor: "" } : { topic: text.slice(0, slash), anchor: text.slice(slash + 1) };
}

/** The address of a topic or heading inside the Help view, for links from other views. */
export const helpHref = (topic: string, anchor = ""): string => `/help#${topic}${anchor ? `/${anchor}` : ""}`;
