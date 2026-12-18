// Help search: tokenising, building the index, ranking and snippets. Pure functions with no
// imports, so the same file serves the Help view, the generator (pc/scripts/help.mjs) and the
// tests. The Android app has the same algorithm in help/HelpSearch.kt; keep the two in step.

/** One searchable piece of a topic: its introduction, or the text under one heading. */
export type HelpEntry = {
  /** Index of the topic in the bundle's `topics`. */
  t: number;
  /** Heading anchor inside the topic; empty for the introduction. */
  a: string;
  /** Heading text; empty for the introduction. */
  h: string;
  /** Plain text of the piece. */
  x: string;
};

export type HelpIndex = {
  entries: HelpEntry[];
  /** Every token, sorted, so a prefix is one binary search and a walk. */
  tokens: string[];
  /** Per token: entry, weight, entry, weight… */
  postings: number[][];
};

/** What the index needs to know about a topic. */
export type IndexTopic = {
  title: string;
  section: string;
  keywords: string[];
  platforms: string;
};

export type IndexSource = IndexTopic & {
  /** The introduction first (anchor and heading empty), then one per heading. */
  parts: { anchor: string; heading: string; text: string }[];
};

export type HelpHit = {
  entry: number;
  topic: number;
  anchor: string;
  heading: string;
  score: number;
};

export type SearchResult = {
  hits: HelpHit[];
  /** Folded words to highlight: the query terms, and the index tokens a misspelt term stood for. */
  marks: { prefixes: string[]; exact: string[] };
};

export type Snippet = { text: string; ranges: [number, number][] };

// Field boosts. A title word counts ten times a body word.
export const WEIGHT_TITLE = 40;
export const WEIGHT_TITLE_ELSEWHERE = 12;
export const WEIGHT_KEYWORD = 30;
export const WEIGHT_KEYWORD_ELSEWHERE = 8;
export const WEIGHT_HEADING = 30;
export const WEIGHT_SECTION = 6;
export const WEIGHT_BODY = 4;
export const BODY_REPEAT_CAP = 4;

/** Applied when every word of a query of two or more words is in the entry's own heading. */
export const NAME_BONUS = 1.5;

const MAX_TERMS = 8;
const MAX_PER_TOPIC = 3;

/** Lower case, accents removed. */
export function fold(text: string): string {
  return text.normalize("NFD").replace(/[\u0300-\u036f]/g, "").toLowerCase();
}

/** A plural "s" is dropped so "keys" finds "key"; the result is always a prefix of the word. */
export function stem(word: string): string {
  if (word.length > 3 && word.endsWith("s") && !word.endsWith("ss")) {
    return word.slice(0, -1);
  }
  return word;
}

const WORD = /[\p{L}\p{N}]+(?:-[\p{L}\p{N}]+)*/gu;

/**
 * The tokens of a text. "Wi-Fi" gives "wi", "fi" and "wifi", so either spelling is found.
 * Index tokens shorter than two characters are left out; query terms keep them.
 */
export function tokenize(text: string, minLength = 2): string[] {
  const out: string[] = [];
  for (const match of fold(text).matchAll(WORD)) {
    const parts = match[0].split("-");
    for (const part of parts) {
      const token = stem(part);
      if (token.length >= minLength) out.push(token);
    }
    if (parts.length > 1) out.push(stem(parts.join("")));
  }
  return out;
}

/** Builds the index. Deterministic: the same topics always give the same index. */
export function buildIndex(topics: IndexSource[]): HelpIndex {
  const entries: HelpEntry[] = [];
  const weights = new Map<string, Map<number, number>>();
  const add = (token: string, entry: number, weight: number, sum: boolean) => {
    let byEntry = weights.get(token);
    if (!byEntry) {
      byEntry = new Map();
      weights.set(token, byEntry);
    }
    const before = byEntry.get(entry) ?? 0;
    byEntry.set(entry, sum ? before + weight : Math.max(before, weight));
  };

  topics.forEach((topic, t) => {
    topic.parts.forEach((part, p) => {
      const entry = entries.length;
      entries.push({ t, a: part.anchor, h: part.heading, x: part.text });
      const first = p === 0;
      // Body words: a base weight plus a little for repeats.
      const counts = new Map<string, number>();
      for (const token of tokenize(part.text)) counts.set(token, (counts.get(token) ?? 0) + 1);
      for (const [token, count] of counts) {
        add(token, entry, WEIGHT_BODY + Math.min(count - 1, BODY_REPEAT_CAP), false);
      }
      // The fields are added on top of the body weight, the strongest field once.
      const field = new Map<string, number>();
      const boost = (text: string, weight: number) => {
        for (const token of tokenize(text)) field.set(token, Math.max(field.get(token) ?? 0, weight));
      };
      boost(topic.title, first ? WEIGHT_TITLE : WEIGHT_TITLE_ELSEWHERE);
      boost(topic.keywords.join(" "), first ? WEIGHT_KEYWORD : WEIGHT_KEYWORD_ELSEWHERE);
      if (part.heading) boost(part.heading, WEIGHT_HEADING);
      if (first) boost(topic.section, WEIGHT_SECTION);
      for (const [token, weight] of field) add(token, entry, weight, true);
    });
  });

  const tokens = [...weights.keys()].sort();
  const postings = tokens.map((token) => {
    const flat: number[] = [];
    const byEntry = weights.get(token)!;
    for (const entry of [...byEntry.keys()].sort((a, b) => a - b)) flat.push(entry, byEntry.get(entry)!);
    return flat;
  });
  return { entries, tokens, postings };
}

const nameCache = new WeakMap<HelpIndex, string[][]>();

/** Per entry: the tokens of its heading, or of the topic title for an introduction. */
function entryNames(index: HelpIndex, topics: IndexTopic[]): string[][] {
  let names = nameCache.get(index);
  if (!names) {
    names = index.entries.map((entry) => tokenize(entry.h || topics[entry.t].title));
    nameCache.set(index, names);
  }
  return names;
}

/**
 * The words of a query. A single letter is kept only as the last word, where it is the start
 * of a word still being typed; elsewhere ("s pen") it would match half the index.
 */
export function queryTerms(query: string): string[] {
  const all = tokenize(query, 1);
  const kept = all.filter((term, index) => term.length > 1 || index === all.length - 1);
  return [...new Set(kept)].slice(0, MAX_TERMS);
}

/** First index in the sorted `tokens` that is not smaller than `term`. */
function lowerBound(tokens: string[], term: string): number {
  let low = 0;
  let high = tokens.length;
  while (low < high) {
    const mid = (low + high) >>> 1;
    if (tokens[mid] < term) low = mid + 1;
    else high = mid;
  }
  return low;
}

/**
 * True when `a` and `b` are within `limit` edits (insert, delete, replace, or swap of two
 * neighbours). Gives up as soon as a row exceeds the limit.
 */
export function withinEdits(a: string, b: string, limit: number): boolean {
  const n = a.length;
  const m = b.length;
  if (Math.abs(n - m) > limit) return false;
  let before: number[] = [];
  let previous: number[] = [];
  let current: number[] = [];
  for (let j = 0; j <= m; j++) previous.push(j);
  for (let i = 1; i <= n; i++) {
    current = [i];
    let best = i;
    for (let j = 1; j <= m; j++) {
      const cost = a.charCodeAt(i - 1) === b.charCodeAt(j - 1) ? 0 : 1;
      let value = Math.min(previous[j] + 1, current[j - 1] + 1, previous[j - 1] + cost);
      if (
        i > 1 &&
        j > 1 &&
        a.charCodeAt(i - 1) === b.charCodeAt(j - 2) &&
        a.charCodeAt(i - 2) === b.charCodeAt(j - 1)
      ) {
        value = Math.min(value, before[j - 2] + 1);
      }
      current.push(value);
      if (value < best) best = value;
    }
    if (best > limit) return false;
    before = previous;
    previous = current;
  }
  return previous[m] <= limit;
}

/**
 * Entries for `query`, best first.
 *
 * Every word of the query is a prefix: "pres" finds "pressure". A word that is a whole token
 * counts in full, a prefix a little less the more is missing. A word of four letters or more
 * that matches nothing is compared with every token, allowing one typing error (two from
 * eight letters), also against the start of longer tokens. An entry must match every word;
 * when none does, entries matching some of them are listed, well below. An entry whose own
 * heading holds every word of the query is moved up.
 *
 * `platform` keeps topics for "host" or "android"; topics for both always stay.
 */
export function search(
  index: HelpIndex,
  topics: IndexTopic[],
  query: string,
  options: { platform?: "all" | "host" | "android"; limit?: number } = {},
): SearchResult {
  const limit = options.limit ?? 40;
  const platform = options.platform ?? "all";
  const terms = queryTerms(query);
  const marks = { prefixes: [] as string[], exact: [] as string[] };
  if (terms.length === 0) return { hits: [], marks };

  const count = index.entries.length;
  const total = new Float64Array(count);
  const matched = new Uint8Array(count);
  const best = new Float64Array(count);
  const { tokens, postings } = index;

  for (const term of terms) {
    best.fill(0);
    let found = false;
    const apply = (at: number, quality: number) => {
      const list = postings[at];
      for (let i = 0; i < list.length; i += 2) {
        const value = list[i + 1] * quality;
        if (value > best[list[i]]) best[list[i]] = value;
      }
      found = true;
    };
    for (let at = lowerBound(tokens, term); at < tokens.length && tokens[at].startsWith(term); at++) {
      const token = tokens[at];
      apply(at, token.length === term.length ? 1 : 0.55 + (0.35 * term.length) / token.length);
    }
    if (found) {
      marks.prefixes.push(term);
    } else if (term.length >= 4) {
      const edits = term.length >= 8 ? 2 : 1;
      for (let at = 0; at < tokens.length; at++) {
        const token = tokens[at];
        if (token.length < term.length - edits) continue;
        const whole = token.length <= term.length + edits && withinEdits(term, token, edits);
        // A typing error in a word that is still being typed: compare with the token's start.
        const start = !whole && token.length > term.length && withinEdits(term, token.slice(0, term.length), 1);
        if (whole || start) {
          apply(at, whole ? 0.4 : 0.3);
          marks.exact.push(token);
        }
      }
    }
    for (let entry = 0; entry < count; entry++) {
      if (best[entry] > 0) {
        total[entry] += best[entry];
        matched[entry]++;
      }
    }
  }

  const names = entryNames(index, topics);
  const candidates: HelpHit[] = [];
  let anyComplete = false;
  for (let entry = 0; entry < count; entry++) {
    if (matched[entry] === terms.length) {
      anyComplete = true;
      break;
    }
  }
  for (let entry = 0; entry < count; entry++) {
    if (matched[entry] === 0) continue;
    if (anyComplete && matched[entry] < terms.length) continue;
    const item = index.entries[entry];
    const topic = topics[item.t];
    if (platform !== "all" && topic.platforms !== "both" && topic.platforms !== platform) continue;
    let score = total[entry];
    if (!anyComplete) {
      const share = matched[entry] / terms.length;
      score *= share * share;
    }
    // Every word of the query in the heading (or the title, for an introduction): this
    // is the piece that was asked for.
    if (terms.length > 1 && terms.every((term) => names[entry].some((word) => word.startsWith(term)))) {
      score *= NAME_BONUS;
    }
    candidates.push({ entry, topic: item.t, anchor: item.a, heading: item.h, score });
  }
  candidates.sort((a, b) => b.score - a.score || a.entry - b.entry);

  const perTopic = new Map<number, number>();
  const hits: HelpHit[] = [];
  for (const hit of candidates) {
    const used = perTopic.get(hit.topic) ?? 0;
    if (used >= MAX_PER_TOPIC) continue;
    perTopic.set(hit.topic, used + 1);
    hits.push(hit);
    if (hits.length >= limit) break;
  }
  return { hits, marks };
}

/** Where the marked words are in `text`: [start, end) pairs, in order. */
export function highlight(text: string, marks: SearchResult["marks"]): [number, number][] {
  const ranges: [number, number][] = [];
  if (marks.prefixes.length === 0 && marks.exact.length === 0) return ranges;
  const hit = (word: string) => {
    const token = stem(fold(word));
    return marks.prefixes.some((prefix) => token.startsWith(prefix)) || marks.exact.includes(token);
  };
  for (const match of text.matchAll(WORD)) {
    const start = match.index ?? 0;
    const whole = match[0];
    if (whole.includes("-")) {
      if (hit(whole.replace(/-/g, ""))) {
        ranges.push([start, start + whole.length]);
        continue;
      }
      let at = start;
      for (const part of whole.split("-")) {
        if (hit(part)) ranges.push([at, at + part.length]);
        at += part.length + 1;
      }
    } else if (hit(whole)) {
      ranges.push([start, start + whole.length]);
    }
  }
  return ranges;
}

/**
 * About `length` characters of `text` around the first marked word, cut at word boundaries,
 * with the ranges to highlight inside it. Without a marked word: the start of the text.
 */
export function snippet(text: string, marks: SearchResult["marks"], length = 170): Snippet {
  const all = highlight(text, marks);
  let from = 0;
  if (all.length > 0 && all[0][0] > length / 3) {
    from = all[0][0] - Math.floor(length / 4);
    const space = text.indexOf(" ", from);
    from = space >= 0 && space < all[0][0] ? space + 1 : all[0][0];
  }
  let to = Math.min(text.length, from + length);
  if (to < text.length) {
    const space = text.lastIndexOf(" ", to);
    if (space > from + length / 2) to = space;
  }
  const lead = from > 0 ? "\u2026 " : "";
  const tail = to < text.length ? " \u2026" : "";
  const ranges: [number, number][] = [];
  for (const [start, end] of all) {
    if (start >= from && end <= to) ranges.push([start - from + lead.length, end - from + lead.length]);
  }
  return { text: lead + text.slice(from, to) + tail, ranges };
}
