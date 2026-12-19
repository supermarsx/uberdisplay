// One small line icon per kind of action, for buttons: 16 px, 1.5 px stroke, currentColor,
// drawn like the navigation icons (components/icons.tsx). Decorative: the button's label
// carries the meaning, so every icon is aria-hidden.
//
// A button names its action (`<ActionIcon action="install" />`), never an icon directly, so
// two different actions cannot end up with the same picture: each action has its own icon
// below, and the controls check (scripts/check-controls.test.mjs) keeps it that way.
// An action that needs administrator rights also gets the Windows-style shield as a badge
// over its icon (`admin`).

import type { ReactNode } from "react";

const svg = (children: ReactNode, size: number) => (
  <svg
    width={size}
    height={size}
    viewBox="0 0 20 20"
    fill="none"
    stroke="currentColor"
    strokeWidth={1.5}
    strokeLinecap="round"
    strokeLinejoin="round"
    aria-hidden="true"
    focusable="false"
  >
    {children}
  </svg>
);

/** Every action and its picture. Each picture belongs to one action only. */
export const ACTION_ICONS = {
  // Download into a tray.
  install: <path d="M10 3v9M6.5 8.5 10 12l3.5-3.5M3.5 13v2.5a1 1 0 0 0 1 1h11a1 1 0 0 0 1-1V13" />,
  // Trash can.
  remove: <path d="M3.5 5.5h13M8 5.5V4a1 1 0 0 1 1-1h2a1 1 0 0 1 1 1v1.5M5.5 5.5l.8 10.1a1 1 0 0 0 1 .9h5.4a1 1 0 0 0 1-.9l.8-10.1M8.5 8.5v5M11.5 8.5v5" />,
  // Wrench.
  repair: <path d="M12.8 3.4a3.8 3.8 0 0 0-4.6 4.8L3.6 12.8a1.6 1.6 0 0 0 2.3 2.3l4.6-4.6a3.8 3.8 0 0 0 4.8-4.6l-2.2 2.2-2-.4-.4-2z" />,
  // Arrow up in a circle.
  update: (
    <>
      <circle cx="10" cy="10" r="7" />
      <path d="M10 13.5v-7M7 9.5l3-3 3 3" />
    </>
  ),
  // Play.
  start: <path d="M6.5 4.5v11l9-5.5z" />,
  // Square.
  stop: <rect x="5" y="5" width="10" height="10" rx="1" />,
  // A circular arrow with a stop bar: stop then start.
  restart: (
    <>
      <path d="M15.5 10a5.5 5.5 0 1 1-1.6-3.9" />
      <path d="M14.5 3.5v3h-3" />
      <path d="M10 7.5v5" />
    </>
  ),
  // Two arrows chasing each other: read again.
  refresh: (
    <>
      <path d="M4 9a6 6 0 0 1 10.5-3.5L16 7" />
      <path d="M16 3.5V7h-3.5" />
      <path d="M16 11a6 6 0 0 1-10.5 3.5L4 13" />
      <path d="M4 16.5V13h3.5" />
    </>
  ),
  // Folder.
  folder: <path d="M2.5 6V15a1 1 0 0 0 1 1h13a1 1 0 0 0 1-1V7.5a1 1 0 0 0-1-1H9.5L8 4.5H3.5a1 1 0 0 0-1 1z" />,
  // Two sheets.
  copy: (
    <>
      <rect x="7" y="7" width="9" height="10" rx="1" />
      <path d="M13 7V4a1 1 0 0 0-1-1H5a1 1 0 0 0-1 1v9a1 1 0 0 0 1 1h2" />
    </>
  ),
  // The letter i in a circle.
  details: (
    <>
      <circle cx="10" cy="10" r="7" />
      <path d="M10 9v4.5M10 6.5v.01" />
    </>
  ),
  // Sliders.
  configure: <path d="M4 5h7M14 5h2M4 10h2M9 10h7M4 15h9M16 15h0M12.5 3.5v3M7.5 8.5v3M14.5 13.5v3" />,
  // A switch, on.
  enable: (
    <>
      <rect x="2.5" y="6" width="15" height="8" rx="4" />
      <circle cx="13.5" cy="10" r="2.25" fill="currentColor" />
    </>
  ),
  // A switch, off.
  disable: (
    <>
      <rect x="2.5" y="6" width="15" height="8" rx="4" />
      <circle cx="6.5" cy="10" r="2.25" />
    </>
  ),
  // A screen with a plus.
  displayAdd: (
    <>
      <rect x="2.5" y="3.5" width="15" height="10" rx="1" />
      <path d="M7 17h6M10 6v5M7.5 8.5h5" />
    </>
  ),
  // A screen with a minus.
  displayRemove: (
    <>
      <rect x="2.5" y="3.5" width="15" height="10" rx="1" />
      <path d="M7 17h6M7.5 8.5h5" />
    </>
  ),
  // A screen with a number.
  identify: (
    <>
      <rect x="2.5" y="3.5" width="15" height="10" rx="1" />
      <path d="M7 17h6M9 7l1.5-1v5" />
    </>
  ),
  // A plug with arrows: into accessory mode.
  accessoryMode: (
    <>
      <path d="M7 3v3M11 3v3M5.5 6h7v3a3.5 3.5 0 0 1-7 0zM9 12.5V17" />
      <path d="M14 13h3.5M16 11.5l1.5 1.5-1.5 1.5" />
    </>
  ),
  // A plug with an arrow back: the normal mode again.
  normalMode: (
    <>
      <path d="M7 3v3M11 3v3M5.5 6h7v3a3.5 3.5 0 0 1-7 0zM9 12.5V17" />
      <path d="M17.5 13H14M15.5 11.5 14 13l1.5 1.5" />
    </>
  ),
  // A terminal prompt.
  adb: (
    <>
      <rect x="2.5" y="3.5" width="15" height="13" rx="1" />
      <path d="M5.5 8l2.5 2-2.5 2M10 13h4" />
    </>
  ),
  // A shield with a tick.
  signingOk: (
    <>
      <path d="M10 2.5 16 5v4.5c0 3.8-2.6 6.6-6 8-3.4-1.4-6-4.2-6-8V5z" />
      <path d="M7.25 10l2 2 3.5-4" />
    </>
  ),
  // A shield with an exclamation mark.
  signingAlert: (
    <>
      <path d="M10 2.5 16 5v4.5c0 3.8-2.6 6.6-6 8-3.4-1.4-6-4.2-6-8V5z" />
      <path d="M10 6.5v4.5M10 13.5v.01" />
    </>
  ),
  // A person with a raised shield edge: run the app with administrator rights.
  elevate: (
    <>
      <circle cx="8" cy="6.5" r="2.75" />
      <path d="M3 16.5a5 5 0 0 1 8.5-3.5" />
      <path d="M15 10.5l3 1.2v2c0 1.8-1.3 3.1-3 3.8-1.7-.7-3-2-3-3.8v-2z" />
    </>
  ),
  // A speech line with an arrow: send to the device.
  connect: (
    <>
      <path d="M3 10h10M10 6.5 13.5 10 10 13.5" />
      <path d="M16.5 4v12" />
    </>
  ),
  // The arrow away from the bar.
  disconnect: (
    <>
      <path d="M17 10H7M10 6.5 6.5 10 10 13.5" />
      <path d="M3.5 4v12" />
    </>
  ),
} satisfies Record<string, ReactNode>;

export type Action = keyof typeof ACTION_ICONS;

/** The Windows-style shield badge for an action that asks for administrator permission. */
function ShieldBadge() {
  return (
    <svg className="action-icon-badge" width="9" height="10" viewBox="0 0 9 10" aria-hidden="true" focusable="false">
      <path d="M4.5 0 9 1.6v3.1C9 7.2 7 9.1 4.5 10 2 9.1 0 7.2 0 4.7V1.6z" fill="currentColor" />
    </svg>
  );
}

/** The icon of an action, for a button with its label beside it. */
export function ActionIcon({ action, admin, size = 16 }: { action: Action; admin?: boolean; size?: number }) {
  return (
    <span className={`action-icon${admin ? " admin" : ""}`} aria-hidden="true">
      {svg(ACTION_ICONS[action], size)}
      {admin && <ShieldBadge />}
    </span>
  );
}
