"use client";

// Shown when the window is sent to an address that has no page. Says which address, why
// that usually happens and what to do, and records it in the diagnostics event log.

import Link from "next/link";
import { useEffect, useState } from "react";
import { reportEvent } from "./lib/tauri";
import { Card, PageHeader } from "./components/ui";

type Where = { address: string; from: string; at: string };

function reasonFor(address: string): string {
  if (address.startsWith("/device")) {
    return "A device card linked to that device's own settings page, and this build of the app does not contain that page. The device and its settings are not affected.";
  }
  return "A link or button pointed to a page that this build of the app does not contain. It may have been renamed, removed, or not included in this build. Nothing was changed or lost.";
}

export default function NotFound() {
  const [where, setWhere] = useState<Where | null>(null);
  const [copied, setCopied] = useState<"no" | "yes" | "failed">("no");

  useEffect(() => {
    const address = window.location.pathname + window.location.search;
    let from = "";
    try {
      from = document.referrer ? new URL(document.referrer).pathname : "";
    } catch {
      from = "";
    }
    setWhere({ address, from, at: new Date().toISOString() });
    void reportEvent("error", "view.notFound", `No page at ${address}${from ? ` (opened from ${from})` : ""}`);
  }, []);

  const details = where
    ? [
        "Page not found",
        `Address: ${where.address}`,
        `Opened from: ${where.from || "unknown"}`,
        `Time: ${where.at}`,
        `Reason: ${reasonFor(where.address)}`,
      ].join("\n")
    : "";

  async function copy() {
    try {
      await navigator.clipboard.writeText(details);
      setCopied("yes");
    } catch {
      setCopied("failed");
    }
  }

  return (
    <>
      <PageHeader
        eyebrow="Page not found"
        title="This page does not exist"
        lede="The app was sent to an address it has no page for. The rest of the app keeps working."
      />
      <Card title="What happened" subtitle={where ? reasonFor(where.address) : "Reading the address…"}>
        <dl className="metrics">
          <dt>Address</dt>
          <dd>
            <code>{where?.address ?? "…"}</code>
          </dd>
          <dt>Opened from</dt>
          <dd>{where?.from ? <code>{where.from}</code> : "Unknown"}</dd>
          <dt>Time</dt>
          <dd>{where ? new Date(where.at).toLocaleString() : "…"}</dd>
        </dl>
        <p className="muted">
          This is recorded in Diagnostics under the event log as <code>view.notFound</code>. If it happens after
          pressing a button, copy the details and include them with a diagnostics report.
        </p>
        <div className="actions">
          <Link className="button small primary" href="/">
            Back to Devices
          </Link>
          <button className="button small" type="button" onClick={() => window.history.back()}>
            Go back
          </button>
          <button className="button small" type="button" onClick={() => window.location.reload()}>
            Try again
          </button>
          <button className="button small" type="button" onClick={copy} disabled={!where}>
            {copied === "yes" ? "Copied" : copied === "failed" ? "Could not copy" : "Copy details"}
          </button>
          <Link className="button small" href="/diagnostics">
            Open Diagnostics
          </Link>
        </div>
      </Card>
    </>
  );
}
