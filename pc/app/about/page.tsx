"use client";

// About: what this app is, its licence, and every third-party work used across the project.
// The lists come from third-party.json, written by `npm run third-party`
// (pc/scripts/third-party.mjs). Do not edit that file by hand.

import { useEffect, useMemo, useState } from "react";
import { Card, EmptyState, Field, Metric, Metrics, PageHeader } from "../components/ui";
import { platformLabel, useHost } from "../lib/host";
import { isTauri } from "../lib/tauri";
import thirdParty from "./third-party.json";

type Library = { name: string; version: string; license: string; url?: string | null; note?: string };

type Group = {
  id: string;
  title: string;
  source: string;
  /** Shown in full. */
  primary: Library[];
  primaryLabel: string;
  /** Collapsed until opened or searched. */
  rest: Library[];
  restLabel: string;
};

const data = thirdParty as {
  project: { name: string; version: string; license: string; licenseText: string; links: Array<{ label: string; url: string }> };
  rust: {
    target: string;
    direct: Array<Library & { kind: string; local: boolean }>;
    transitive: Library[];
  };
  npm: { direct: Library[]; transitive: Array<Library & { optional: boolean }> };
  fonts: Array<{ name: string; usedFor: string; license: string; licenseFile: string; files: string }>;
  artwork: { statement: string; works: Array<{ file: string; artist: string; title: string; date: string }> };
  android: { source: string; libraries: Array<Library & { id: string; bundled: boolean }> } | null;
};

const GROUPS: Group[] = [
  {
    id: "rust",
    title: "Windows host: Rust crates",
    source: `cargo metadata, resolved for ${data.rust.target}. Development-only crates are left out.`,
    primary: data.rust.direct.map((item) => ({
      ...item,
      note: item.local ? `${item.kind}, in this repository` : item.kind,
    })),
    primaryLabel: "Direct dependencies",
    rest: data.rust.transitive,
    restLabel: "Transitive dependencies",
  },
  {
    id: "npm",
    title: "Windows host: npm packages",
    source: "package.json and package-lock.json, production dependencies only.",
    primary: data.npm.direct,
    primaryLabel: "Direct dependencies",
    rest: data.npm.transitive.map((item) => ({
      ...item,
      note: item.optional ? "optional, platform-specific" : undefined,
    })),
    restLabel: "Transitive dependencies",
  },
  {
    id: "fonts",
    title: "Fonts",
    source: "Self-hosted with the app; licence texts are in public/fonts.",
    primary: data.fonts.map((font) => ({
      name: font.name,
      version: "",
      license: font.license,
      note: font.usedFor,
    })),
    primaryLabel: "Typefaces",
    rest: [],
    restLabel: "",
  },
  {
    id: "artwork",
    title: "Artwork",
    source: `${data.artwork.statement} They are shown faded behind each view.`,
    primary: data.artwork.works.map((work) => ({
      name: work.title,
      version: work.date,
      license: "Public domain",
      note: work.artist,
    })),
    primaryLabel: "Paintings",
    rest: [],
    restLabel: "",
  },
  ...(data.android
    ? [
        {
          id: "android",
          title: "Android app",
          source: `From ${data.android.source}.`,
          primary: data.android.libraries.map((item) => ({
            ...item,
            note: item.bundled ? `${item.id} (bundled file)` : item.id,
          })),
          primaryLabel: "Libraries",
          rest: [],
          restLabel: "",
        },
      ]
    : []),
];

/** Opens in the system browser: through the Tauri shell in the app, a new tab otherwise. */
function ExternalLink({ href, className, children }: { href: string; className?: string; children: React.ReactNode }) {
  const open = async (event: React.MouseEvent<HTMLAnchorElement>) => {
    if (!isTauri()) {
      return;
    }
    event.preventDefault();
    try {
      const shell = await import("@tauri-apps/api/shell");
      await shell.open(href);
    } catch (err) {
      console.error(`Could not open ${href}`, err);
    }
  };
  return (
    <a className={className} href={href} target="_blank" rel="noreferrer noopener" onClick={open}>
      {children}
    </a>
  );
}

function LibraryTable({ items, artwork }: { items: Library[]; artwork?: boolean }) {
  const versionHeading = artwork ? "Date" : "Version";
  const noteHeading = artwork ? "Artist" : "Note";
  const hasVersion = items.some((item) => item.version);
  const hasNote = items.some((item) => item.note);
  return (
    <div className="table-wrap">
      <table>
        <thead>
          <tr>
            <th scope="col">{artwork ? "Title" : "Name"}</th>
            {hasVersion && <th scope="col">{versionHeading}</th>}
            <th scope="col">Licence</th>
            {hasNote && <th scope="col">{noteHeading}</th>}
          </tr>
        </thead>
        <tbody>
          {items.map((item) => (
            <tr key={`${item.name}@${item.version}@${item.note ?? ""}`}>
              <th scope="row">{item.name}</th>
              {hasVersion && <td className="num">{item.version}</td>}
              <td>{item.license}</td>
              {hasNote && <td className="muted">{item.note ?? ""}</td>}
            </tr>
          ))}
        </tbody>
      </table>
    </div>
  );
}

export default function AboutPage() {
  const { platform, status } = useHost();
  const [appVersion, setAppVersion] = useState<string | null>(null);
  const [tauriVersion, setTauriVersion] = useState<string | null>(null);
  const [osInfo, setOsInfo] = useState<string | null>(null);
  const [query, setQuery] = useState("");
  const [groupFilter, setGroupFilter] = useState("all");

  useEffect(() => {
    if (!isTauri()) {
      return;
    }
    let cancelled = false;
    (async () => {
      try {
        const app = await import("@tauri-apps/api/app");
        const [version, runtime] = await Promise.all([app.getVersion(), app.getTauriVersion()]);
        if (!cancelled) {
          setAppVersion(version);
          setTauriVersion(runtime);
        }
      } catch (_error) {
        // The version from tauri.conf.json, recorded when the list was generated, stands in.
      }
    })();
    (async () => {
      try {
        const os = await import("@tauri-apps/api/os");
        const [kind, version, arch] = await Promise.all([os.type(), os.version(), os.arch()]);
        if (!cancelled) {
          const name = kind === "Darwin" ? "macOS" : kind === "Windows_NT" ? "Windows" : "Linux";
          setOsInfo(`${name} ${version} (${arch})`);
        }
      } catch (_error) {
        // Falls back to the platform name the host reports.
      }
    })();
    return () => {
      cancelled = true;
    };
  }, []);

  const needle = query.trim().toLowerCase();
  const matches = (item: Library) =>
    !needle || `${item.name} ${item.version} ${item.license} ${item.note ?? ""}`.toLowerCase().includes(needle);

  const visible = useMemo(
    () =>
      GROUPS.filter((group) => groupFilter === "all" || group.id === groupFilter)
        .map((group) => ({ ...group, primary: group.primary.filter(matches), rest: group.rest.filter(matches) }))
        .filter((group) => group.primary.length + group.rest.length > 0),
    // `matches` depends only on `needle`
    // eslint-disable-next-line react-hooks/exhaustive-deps
    [needle, groupFilter]
  );
  const total = GROUPS.reduce((sum, group) => sum + group.primary.length + group.rest.length, 0);
  const shown = visible.reduce((sum, group) => sum + group.primary.length + group.rest.length, 0);

  return (
    <>
      <PageHeader
        eyebrow="About"
        title={data.project.name}
        lede="A second display for your PC on an Android device. An independent open-source project, not affiliated with Uber Technologies."
      >
        {data.project.links.map((link) => (
          <ExternalLink key={link.url} className="button" href={link.url}>
            {link.label}
          </ExternalLink>
        ))}
      </PageHeader>

      <div className="grid">
        <Card className="span-5" title="This app" subtitle="Version and platform">
          <div className="about-identity">
            {/* eslint-disable-next-line @next/next/no-img-element */}
            <img src="/mark.svg" alt="" width={56} height={56} />
            <div>
              <p className="about-name">{data.project.name}</p>
              <p className="muted">Version {appVersion ?? data.project.version}</p>
            </div>
          </div>
          <Metrics>
            <Metric label="Version" hint={appVersion ? undefined : "From tauri.conf.json"}>
              {appVersion ?? data.project.version}
            </Metric>
            <Metric label="Platform">
              {osInfo ?? (platform !== "unknown" ? platformLabel(platform) : "Not reported")}
            </Metric>
            <Metric label="Protocol">v{status.protocolVersion}</Metric>
            <Metric label="Tauri">{tauriVersion ?? "Not running in the host shell"}</Metric>
          </Metrics>
          {data.project.links.length > 0 && (
            <ul className="about-links">
              {data.project.links.map((link) => (
                <li key={link.url}>
                  {link.label}: <ExternalLink href={link.url}>{link.url}</ExternalLink>
                </li>
              ))}
            </ul>
          )}
        </Card>

        <Card className="span-7" title="Licence" subtitle={`${data.project.name} is released under the ${data.project.license}`}>
          <pre className="license-text" tabIndex={0} aria-label="Licence text">
            {data.project.licenseText}
          </pre>
        </Card>
      </div>

      <Card
        title="Open-source libraries"
        subtitle="Every third-party work used across UberDisplay, with the licence its own metadata states"
      >
        <div className="form-grid">
          <Field label="Search" hint={`${shown} of ${total} shown`}>
            <input
              className="input"
              type="search"
              value={query}
              onChange={(event) => setQuery(event.target.value)}
              placeholder="Name, version or licence"
              autoComplete="off"
              spellCheck={false}
            />
          </Field>
          <Field label="Group">
            <select className="input" value={groupFilter} onChange={(event) => setGroupFilter(event.target.value)}>
              <option value="all">All groups</option>
              {GROUPS.map((group) => (
                <option key={group.id} value={group.id}>
                  {group.title}
                </option>
              ))}
            </select>
          </Field>
        </div>
        <p className="sr-only" role="status">
          {shown} of {total} entries shown
        </p>

        {visible.length === 0 && (
          <EmptyState
            title="Nothing matches"
            actions={
              <button
                className="button small"
                type="button"
                onClick={() => {
                  setQuery("");
                  setGroupFilter("all");
                }}
              >
                Clear the filter
              </button>
            }
          >
            No library, font or artwork matches “{query.trim()}”.
          </EmptyState>
        )}

        {visible.map((group) => (
          <section className="library-group" key={group.id} aria-labelledby={`group-${group.id}`}>
            <div>
              <h3 id={`group-${group.id}`}>{group.title}</h3>
              <p className="note">{group.source}</p>
            </div>
            {group.primary.length > 0 && (
              <>
                <p className="eyebrow">
                  {group.primaryLabel} ({group.primary.length})
                </p>
                <LibraryTable items={group.primary} artwork={group.id === "artwork"} />
              </>
            )}
            {group.rest.length > 0 && (
              // Opened while searching so matches are never hidden
              <details className="disclosure" open={needle ? true : undefined}>
                <summary>
                  {group.restLabel} ({group.rest.length})
                </summary>
                <div className="disclosure-body">
                  <LibraryTable items={group.rest} />
                </div>
              </details>
            )}
          </section>
        ))}

        {!data.android && (groupFilter === "all" || groupFilter === "android") && !needle && (
          <p className="note">
            The Android app&apos;s libraries are listed here once its build provides them; no list was present when this
            one was generated.
          </p>
        )}
      </Card>
    </>
  );
}
