"use client";

// Help: the documentation of both apps, built in. A topic tree by section, an article pane,
// and a search box that filters as you type. Everything is in the bundle (help-data.json),
// so the view works with no network.
//
// Deep links: /help#<topic> and /help#<topic>/<heading> (see helpHref in model.ts).
// Keys: "/" puts the cursor in the search box, Down and Up move through the results, Enter
// opens one, Esc clears the search and then leaves the box. F1 and Ctrl+K come from
// HelpShortcuts in the window shell.

import Link from "next/link";
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { PageHeader } from "../components/ui";
import { isTauri } from "../lib/tauri";
import { HELP } from "./data";
import { FOCUS_EVENT, FOCUS_FLAG } from "./HelpShortcuts";
import { helpHref, parseHash, topicMatches, type Block, type PlatformFilter, type Span, type Topic } from "./model";
import { search, snippet, type Snippet } from "./search";
import "./help.css";

const FILTERS: [PlatformFilter, string][] = [
  ["all", "All"],
  ["host", "This PC"],
  ["android", "Device"],
];
const FILTER_KEY = "ud-help-platform";
const PLATFORM_LABEL: Record<Topic["platforms"], string> = {
  both: "This PC and the device",
  host: "This PC",
  android: "Device",
};
const TOPIC_BY_ID = new Map(HELP.topics.map((topic, index) => [topic.id, index]));
const FIRST_TOPIC = HELP.topics[0]?.id ?? "";

type Place = { topic: string; anchor: string };
type OpenTopic = (topic: string, anchor?: string) => void;

/** Opens in the system browser: through the Tauri shell in the app, a new tab otherwise. */
function ExternalLink({ href, children }: { href: string; children: React.ReactNode }) {
  const open = async (event: React.MouseEvent<HTMLAnchorElement>) => {
    if (!isTauri()) return;
    event.preventDefault();
    try {
      const shell = await import("@tauri-apps/api/shell");
      await shell.open(href);
    } catch (err) {
      console.error(`Could not open ${href}`, err);
    }
  };
  return (
    <a href={href} target="_blank" rel="noreferrer noopener" onClick={open}>
      {children}
    </a>
  );
}

function styled(span: Span, key: number) {
  let node: React.ReactNode = span.t;
  if (span.c) node = <code>{node}</code>;
  if (span.b) node = <strong>{node}</strong>;
  if (span.i) node = <em>{node}</em>;
  return <span key={key}>{node}</span>;
}

/** Text with its links. Only the link kinds the generator accepts are turned into links. */
function Spans({ spans, open }: { spans: Span[]; open: OpenTopic }) {
  return (
    <>
      {spans.map((span, key) => {
        const body = styled(span, key);
        const to = span.to;
        if (!to) return body;
        if (to.startsWith("topic:")) {
          const [id, anchor = ""] = to.slice(6).split("#");
          return (
            <a
              key={key}
              href={helpHref(id, anchor)}
              onClick={(event) => {
                event.preventDefault();
                open(id, anchor);
              }}
            >
              {body}
            </a>
          );
        }
        if (to.startsWith("host:")) {
          return (
            <Link key={key} href={to.slice(5)}>
              {body}
            </Link>
          );
        }
        if (to.startsWith("https://")) {
          return (
            <ExternalLink key={key} href={to}>
              {body}
            </ExternalLink>
          );
        }
        // android: targets open a screen of the app on the device; here they are text.
        return body;
      })}
    </>
  );
}

function BlockView({ block, topic, open }: { block: Block; topic: string; open: OpenTopic }) {
  switch (block.k) {
    case "h": {
      const Heading = block.l === 2 ? "h3" : "h4";
      return (
        <Heading id={`help-${block.id}`} className="help-heading" tabIndex={-1}>
          <Spans spans={block.s} open={open} />
          <a
            className="help-anchor"
            href={helpHref(topic, block.id)}
            aria-label="Link to this heading"
            onClick={(event) => {
              event.preventDefault();
              open(topic, block.id);
            }}
          >
            #
          </a>
        </Heading>
      );
    }
    case "p":
      return (
        <p>
          <Spans spans={block.s} open={open} />
        </p>
      );
    case "ul":
    case "ol": {
      const List = block.k;
      return (
        <List>
          {block.items.map((item, index) => (
            <li key={index}>
              <Spans spans={item} open={open} />
            </li>
          ))}
        </List>
      );
    }
    case "table":
      return (
        <div className="table-wrap help-table">
          <table>
            <thead>
              <tr>
                {block.head.map((cell, index) => (
                  <th key={index} scope="col">
                    <Spans spans={cell} open={open} />
                  </th>
                ))}
              </tr>
            </thead>
            <tbody>
              {block.rows.map((row, r) => (
                <tr key={r}>
                  {row.map((cell, c) => (
                    <td key={c}>
                      <Spans spans={cell} open={open} />
                    </td>
                  ))}
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      );
    case "note":
      return (
        <p className={`help-note ${block.tone}`}>
          <strong>{block.tone === "warning" ? "Warning" : "Note"}</strong>
          <span>
            <Spans spans={block.s} open={open} />
          </span>
        </p>
      );
    case "code":
      return <pre className="help-code">{block.text}</pre>;
    default:
      return null;
  }
}

/** A snippet with its matches marked. */
function Marked({ value }: { value: Snippet }) {
  const out: React.ReactNode[] = [];
  let at = 0;
  value.ranges.forEach(([start, end], index) => {
    if (start > at) out.push(value.text.slice(at, start));
    out.push(<mark key={index}>{value.text.slice(start, end)}</mark>);
    at = end;
  });
  if (at < value.text.length) out.push(value.text.slice(at));
  return <>{out}</>;
}

function Article({ topic, open }: { topic: Topic; open: OpenTopic }) {
  const headings = topic.blocks.filter((block): block is Extract<Block, { k: "h" }> => block.k === "h" && block.l === 2);
  const hostLinks = topic.links.filter((link) => link.to.startsWith("host:") && link.to !== "host:/help");
  const deviceLinks = topic.links.filter((link) => link.to.startsWith("android:"));
  return (
    <article className="card help-article" aria-labelledby="help-topic-title">
      <header className="help-article-head">
        <p className="eyebrow">{topic.section}</p>
        <h2 id="help-topic-title" tabIndex={-1}>
          {topic.title}
        </h2>
        <p className="help-meta">
          <span className="tag">{PLATFORM_LABEL[topic.platforms]}</span>
        </p>
        {(hostLinks.length > 0 || deviceLinks.length > 0) && (
          <div className="help-related" aria-label="Related settings">
            {hostLinks.map((link) => (
              <Link key={link.to} className="button small" href={link.to.slice(5)}>
                {link.label}
              </Link>
            ))}
            {deviceLinks.length > 0 && (
              <span className="note">On the device: {deviceLinks.map((link) => link.label).join(", ")}.</span>
            )}
          </div>
        )}
      </header>
      {headings.length > 2 && (
        <nav className="help-toc" aria-label="On this page">
          <p className="eyebrow">On this page</p>
          <ul>
            {headings.map((heading) => (
              <li key={heading.id}>
                <a
                  href={helpHref(topic.id, heading.id)}
                  onClick={(event) => {
                    event.preventDefault();
                    open(topic.id, heading.id);
                  }}
                >
                  {heading.s.map((span) => span.t).join("")}
                </a>
              </li>
            ))}
          </ul>
        </nav>
      )}
      <div className="help-body">
        {topic.blocks.map((block, index) => (
          <BlockView key={index} block={block} topic={topic.id} open={open} />
        ))}
      </div>
    </article>
  );
}

export default function HelpPage() {
  const [query, setQuery] = useState("");
  const [platform, setPlatform] = useState<PlatformFilter>("all");
  const [place, setPlace] = useState<Place>({ topic: FIRST_TOPIC, anchor: "" });
  const [selected, setSelected] = useState(0);
  const input = useRef<HTMLInputElement>(null);
  const results = useRef<HTMLUListElement>(null);
  /** Set when the place changed by an action here, so the article is scrolled to it. */
  const jump = useRef(false);

  const open = useCallback<OpenTopic>((topic, anchor = "") => {
    if (!TOPIC_BY_ID.has(topic)) return;
    jump.current = true;
    setPlace({ topic, anchor });
    window.history.replaceState(null, "", `#${topic}${anchor ? `/${anchor}` : ""}`);
  }, []);

  // The address decides the first topic, and follows links from other views.
  useEffect(() => {
    const read = () => {
      const wanted = parseHash(window.location.hash);
      if (wanted && TOPIC_BY_ID.has(wanted.topic)) {
        jump.current = wanted.anchor !== "";
        setPlace(wanted);
      }
    };
    read();
    window.addEventListener("hashchange", read);
    return () => window.removeEventListener("hashchange", read);
  }, []);

  useEffect(() => {
    try {
      const saved = window.localStorage.getItem(FILTER_KEY);
      if (saved === "host" || saved === "android" || saved === "all") setPlatform(saved);
    } catch {
      // No storage: the filter starts at All.
    }
  }, []);

  const choosePlatform = (value: PlatformFilter) => {
    setPlatform(value);
    setSelected(0);
    try {
      window.localStorage.setItem(FILTER_KEY, value);
    } catch {
      // Not remembered.
    }
  };

  // "/" from anywhere on the view, and Ctrl+K from the shell, put the cursor in the box.
  useEffect(() => {
    const focus = () => {
      input.current?.focus();
      input.current?.select();
    };
    const onKey = (event: KeyboardEvent) => {
      if (event.key !== "/" || event.ctrlKey || event.metaKey || event.altKey) return;
      const target = event.target as HTMLElement | null;
      if (target && (target.isContentEditable || /^(INPUT|TEXTAREA|SELECT)$/.test(target.tagName))) return;
      if (document.querySelector("dialog[open]")) return;
      event.preventDefault();
      focus();
    };
    window.addEventListener("keydown", onKey);
    window.addEventListener(FOCUS_EVENT, focus);
    try {
      if (window.sessionStorage.getItem(FOCUS_FLAG)) {
        window.sessionStorage.removeItem(FOCUS_FLAG);
        focus();
      }
    } catch {
      // No storage: nothing was asked for.
    }
    return () => {
      window.removeEventListener("keydown", onKey);
      window.removeEventListener(FOCUS_EVENT, focus);
    };
  }, []);

  const searching = query.trim() !== "";
  const found = useMemo(() => search(HELP.index, HELP.topics, query, { platform }), [query, platform]);
  const rows = useMemo(
    () =>
      found.hits.map((hit) => ({
        hit,
        topic: HELP.topics[hit.topic],
        text: snippet(HELP.index.entries[hit.entry].x, found.marks),
      })),
    [found],
  );
  const active = Math.min(selected, Math.max(rows.length - 1, 0));

  const tree = useMemo(
    () =>
      HELP.sections
        .map((section) => ({
          section,
          topics: HELP.topics.filter((topic) => topic.section === section && topicMatches(topic, platform)),
        }))
        .filter((group) => group.topics.length > 0),
    [platform],
  );

  const topic = HELP.topics[TOPIC_BY_ID.get(place.topic) ?? 0];

  // After opening a topic or heading from here: bring it to the top of the view.
  useEffect(() => {
    if (!jump.current) return;
    jump.current = false;
    const target = place.anchor ? document.getElementById(`help-${place.anchor}`) : document.getElementById("help-topic-title");
    target?.scrollIntoView({ block: "start" });
  }, [place]);

  // Keep the selected result in sight while the arrow keys move it.
  useEffect(() => {
    results.current?.querySelector('[aria-selected="true"]')?.scrollIntoView({ block: "nearest" });
  }, [active, rows]);

  const onSearchKey = (event: React.KeyboardEvent<HTMLInputElement>) => {
    if (event.key === "ArrowDown" || event.key === "ArrowUp") {
      if (rows.length === 0) return;
      event.preventDefault();
      const step = event.key === "ArrowDown" ? 1 : -1;
      setSelected((active + step + rows.length) % rows.length);
    } else if (event.key === "Enter") {
      const row = rows[active];
      if (row) {
        event.preventDefault();
        open(row.topic.id, row.hit.anchor);
      }
    } else if (event.key === "Escape") {
      event.preventDefault();
      if (query) {
        setQuery("");
        setSelected(0);
      } else {
        input.current?.blur();
      }
    }
  };

  return (
    <>
      <PageHeader
        eyebrow="Help"
        title="Documentation"
        lede="How to set up and use UberDisplay on this PC and on the device. Built into the app; no network is used."
      />

      <div className="help-tools">
        <div className="help-search">
          <label className="sr-only" htmlFor="help-search-input">
            Search the documentation
          </label>
          <input
            id="help-search-input"
            ref={input}
            className="input"
            type="search"
            role="combobox"
            aria-expanded={searching}
            aria-controls="help-results"
            aria-autocomplete="list"
            aria-activedescendant={searching && rows[active] ? `help-result-${active}` : undefined}
            placeholder="Search the documentation"
            autoComplete="off"
            spellCheck={false}
            value={query}
            onChange={(event) => {
              setQuery(event.target.value);
              setSelected(0);
            }}
            onKeyDown={onSearchKey}
          />
          <kbd className="help-key" aria-hidden="true">
            /
          </kbd>
        </div>
        <fieldset className="help-filter">
          <legend className="sr-only">Show topics for</legend>
          <div className="segmented">
            {FILTERS.map(([value, label]) => (
              <label key={value}>
                <input
                  type="radio"
                  name="help-platform"
                  value={value}
                  checked={platform === value}
                  onChange={() => choosePlatform(value)}
                />
                {label}
              </label>
            ))}
          </div>
        </fieldset>
      </div>

      <div className="help-layout">
        <nav className="card help-nav" aria-label={searching ? "Search results" : "Topics"}>
          <p className="sr-only" role="status">
            {searching ? `${rows.length} ${rows.length === 1 ? "result" : "results"}` : ""}
          </p>
          {searching ? (
            rows.length === 0 ? (
              <div className="help-empty">
                <h3>No matches</h3>
                <p>
                  Nothing in the documentation matches &ldquo;{query.trim()}&rdquo;
                  {platform !== "all" ? " for this filter" : ""}. Try fewer or different words.
                </p>
              </div>
            ) : (
              <ul id="help-results" ref={results} className="help-results" role="listbox" aria-label="Search results">
                {rows.map((row, index) => (
                  <li
                    key={`${row.hit.entry}`}
                    id={`help-result-${index}`}
                    role="option"
                    aria-selected={index === active}
                    className="help-result"
                    onClick={() => {
                      setSelected(index);
                      open(row.topic.id, row.hit.anchor);
                    }}
                  >
                    <span className="help-result-title">
                      {row.topic.title}
                      {row.hit.heading ? <span className="help-result-heading"> &rsaquo; {row.hit.heading}</span> : null}
                    </span>
                    <span className="help-result-section">{row.topic.section}</span>
                    <span className="help-result-text">
                      <Marked value={row.text} />
                    </span>
                  </li>
                ))}
              </ul>
            )
          ) : (
            tree.map((group) => (
              <div key={group.section} className="help-group">
                <p className="eyebrow">{group.section}</p>
                <ul>
                  {group.topics.map((item) => (
                    <li key={item.id}>
                      <a
                        className="help-topic"
                        href={helpHref(item.id)}
                        aria-current={item.id === topic.id ? "page" : undefined}
                        onClick={(event) => {
                          event.preventDefault();
                          open(item.id);
                        }}
                      >
                        {item.title}
                      </a>
                    </li>
                  ))}
                </ul>
              </div>
            ))
          )}
        </nav>

        {/* Keyed by topic, so a new article fades in like a new view does. */}
        <div className="help-pane view-transition" key={topic.id}>
          <Article topic={topic} open={open} />
        </div>
      </div>
    </>
  );
}
