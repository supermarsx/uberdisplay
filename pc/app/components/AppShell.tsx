"use client";

// The window: bezel, title bar, navigation, the current view over its painting, status bar.

import Link from "next/link";
import { usePathname } from "next/navigation";
import { useEffect, useRef } from "react";
import { HostProvider, platformLabel, titleCase, useHost } from "../lib/host";
import TitleBar from "./TitleBar";
import { ToastProvider } from "./Toast";
import ErrorBoundary from "./ErrorBoundary";
import { GlobalErrorHandlers, StoreNotices } from "./Failure";
import { Notice } from "./Notice";
import { Status, type Tone } from "./ui";
import FirstRun, { Splash } from "./FirstRun";
import PairDialog from "./PairDialog";
import {
  DevicesIcon,
  DiagnosticsIcon,
  DisplayIcon,
  DriverIcon,
  InputIcon,
  SessionIcon,
  SettingsIcon,
  AboutIcon,
} from "./icons";
import HelpShortcuts, { HelpIcon } from "../help/HelpShortcuts";

type NavItem = {
  href: string;
  view: string;
  label: string;
  icon: (props: { size?: number }) => JSX.Element;
};

export const NAV: NavItem[] = [
  { href: "/", view: "devices", label: "Devices", icon: DevicesIcon },
  { href: "/session", view: "session", label: "Session", icon: SessionIcon },
  { href: "/display", view: "display", label: "Display & codec", icon: DisplayIcon },
  { href: "/driver", view: "driver", label: "Driver", icon: DriverIcon },
  { href: "/input", view: "input", label: "Input", icon: InputIcon },
  { href: "/settings", view: "settings", label: "Settings", icon: SettingsIcon },
  { href: "/diagnostics", view: "diagnostics", label: "Diagnostics", icon: DiagnosticsIcon },
  { href: "/about", view: "about", label: "About", icon: AboutIcon },
  { href: "/help", view: "help", label: "Help", icon: HelpIcon },
];

const normalise = (path: string) => (path.length > 1 ? path.replace(/\/+$/, "").replace(/\.html$/, "") : path);

const LIFECYCLE_TONE: Record<string, Tone> = {
  idle: "idle",
  connecting: "busy",
  configured: "ok",
  streaming: "ok",
  error: "danger",
};

function StatusBar() {
  const { backend, status, lifecycle, stats, platform } = useHost();
  return (
    <footer className="statusbar" aria-label="Host status">
      {backend === "loading" && <Status tone="busy">Connecting to host</Status>}
      {backend === "offline" && <Status tone="danger">Host backend not reachable</Status>}
      {backend === "online" && (
        <>
          <Status tone={LIFECYCLE_TONE[lifecycle] ?? "idle"}>Session {titleCase(lifecycle).toLowerCase()}</Status>
          <Status tone={status.driver.installed ? (status.driver.active ? "ok" : "warn") : "idle"}>
            {status.driver.installed ? (status.driver.active ? "Driver active" : "Driver installed") : "Driver not installed"}
          </Status>
          {lifecycle === "streaming" && (
            <span className="wide-only">
              {stats.fps.toFixed(1)} fps, {stats.bitrateKbps} kbps
            </span>
          )}
        </>
      )}
      <span className="push wide-only">{platform !== "unknown" ? platformLabel(platform) : ""}</span>
      <span>Protocol v{status.protocolVersion}</span>
    </footer>
  );
}

function Frame({ children }: { children: React.ReactNode }) {
  const pathname = normalise(usePathname() ?? "/");
  const { refreshStatus, backend, backendError, stale, platform } = useHost();
  // The driver view is Windows-only; it stays listed until the host says otherwise.
  const items = NAV.filter((item) => item.view !== "driver" || platform === "windows" || platform === "unknown");
  const scroller = useRef<HTMLDivElement>(null);
  const firstRender = useRef(true);
  const current = NAV.find((item) => item.href === pathname) ?? NAV[0];

  // A new view starts at its top with fresh status, as each page load used to.
  useEffect(() => {
    if (firstRender.current) {
      firstRender.current = false;
      return;
    }
    scroller.current?.scrollTo({ top: 0 });
    refreshStatus();
  }, [pathname, refreshStatus]);

  return (
    <div className="window">
      <a className="skip" href="#main">
        Skip to content
      </a>
      <TitleBar />
      <HelpShortcuts />
      <div className="frame">
        <nav className="sidebar" aria-label="Views">
          <p className="sidebar-label">Host</p>
          {items.map((item) => {
            const Icon = item.icon;
            return (
              <Link
                key={item.href}
                className="nav-link"
                href={item.href}
                aria-current={item.href === current.href ? "page" : undefined}
                title={item.label}
              >
                <Icon />
                <span>{item.label}</span>
              </Link>
            );
          })}
        </nav>
        <div className="view" data-view={current.view}>
          <div className="view-scroll" ref={scroller}>
            <main className="page" id="main" tabIndex={-1} aria-labelledby="page-title">
              {backend === "offline" && (
                <Notice
                  id="shell.backendOffline"
                  stateKey="offline"
                  tone="error"
                  title="The host backend is not reachable."
                  actions={
                    <button className="button small" type="button" onClick={() => refreshStatus()}>
                      Try again
                    </button>
                  }
                >
                  {stale.has("status") && stale.size > 0
                    ? "The values shown are the last ones that were read and may be out of date. Actions will fail until the host answers."
                    : "This window shows the interface only: values are empty and actions will fail until the host answers."}
                  {backendError ? ` Reason: ${backendError}` : ""}
                </Notice>
              )}
              {backend === "online" && stale.size > 0 && (
                <Notice
                  id="shell.stale"
                  stateKey={Array.from(stale).sort().join(",")}
                  tone="warning"
                  title="Some values could not be refreshed."
                >
                  The last ones that were read are shown and may be out of date ({Array.from(stale).join(", ")}). They are read
                  again every few seconds.
                </Notice>
              )}
              <StoreNotices />
              {/* Keyed by view, so each one fades and settles in (globals.css: view-in). */}
              <div className="view-transition" key={pathname}>
                {/* A view that throws is replaced by its failure; the shell and the other views keep working. */}
                <ErrorBoundary what={`The ${current.label} view`} resetKey={pathname}>
                  {children}
                </ErrorBoundary>
              </div>
            </main>
          </div>
        </div>
      </div>
      <StatusBar />
      {["n", "s", "w", "e", "nw", "ne", "sw", "se"].map((edge) => (
        <div key={edge} className={`resize-edge ${edge}`} aria-hidden="true" />
      ))}
    </div>
  );
}

export default function AppShell({ children }: { children: React.ReactNode }) {
  return (
    // The outer boundary catches a failure in the shell itself; only reloading the window helps then.
    <ErrorBoundary what="The app window" reloadLabel="Reload the window" onReload={() => window.location.reload()}>
      <GlobalErrorHandlers />
      <HostProvider>
        <ToastProvider>
          <Frame>{children}</Frame>
          <PairDialog />
          <FirstRun />
          <Splash />
        </ToastProvider>
      </HostProvider>
    </ErrorBoundary>
  );
}
