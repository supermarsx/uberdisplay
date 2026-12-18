// Line icons for navigation and window chrome. Decorative: the label next to each one
// carries the meaning.

type IconProps = { size?: number };

const base = (size: number) => ({
  width: size,
  height: size,
  viewBox: "0 0 20 20",
  fill: "none",
  stroke: "currentColor",
  strokeWidth: 1.5,
  strokeLinecap: "round" as const,
  strokeLinejoin: "round" as const,
  "aria-hidden": true,
  focusable: false,
});

export const DevicesIcon = ({ size = 18 }: IconProps) => (
  <svg {...base(size)}>
    <rect x="2.5" y="4" width="11" height="9" rx="1" />
    <path d="M5.5 16h5M8 13v3" />
    <rect x="12" y="8" width="5.5" height="9" rx="1" fill="var(--bg)" />
  </svg>
);

export const SessionIcon = ({ size = 18 }: IconProps) => (
  <svg {...base(size)}>
    <circle cx="10" cy="10" r="7.25" />
    <path d="M8.25 7.25v5.5L13 10z" />
  </svg>
);

export const DisplayIcon = ({ size = 18 }: IconProps) => (
  <svg {...base(size)}>
    <rect x="2.5" y="3.5" width="15" height="10" rx="1" />
    <path d="M7 17h6M10 13.5V17" />
  </svg>
);

export const DriverIcon = ({ size = 18 }: IconProps) => (
  <svg {...base(size)}>
    <rect x="5" y="5" width="10" height="10" rx="1" />
    <path d="M8 2.5V5M12 2.5V5M8 15v2.5M12 15v2.5M2.5 8H5M2.5 12H5M15 8h2.5M15 12h2.5" />
  </svg>
);

export const InputIcon = ({ size = 18 }: IconProps) => (
  <svg {...base(size)}>
    <path d="M13.5 3.5l3 3L7 16l-4 1 1-4z" />
    <path d="M11.5 5.5l3 3" />
  </svg>
);

export const SettingsIcon = ({ size = 18 }: IconProps) => (
  <svg {...base(size)}>
    <path d="M3 6h7M14 6h3M3 14h3M10 14h7" />
    <circle cx="12" cy="6" r="2" />
    <circle cx="8" cy="14" r="2" />
  </svg>
);

export const DiagnosticsIcon = ({ size = 18 }: IconProps) => (
  <svg {...base(size)}>
    <path d="M2.5 10.5h3l2-5 3.5 9 2-4h4.5" />
  </svg>
);

export const ThemeIcon = ({ size = 16, choice }: IconProps & { choice: "system" | "dark" | "light" }) => (
  <svg {...base(size)}>
    {choice === "dark" && <path d="M16 11.5A6.5 6.5 0 0 1 8.5 4a6.5 6.5 0 1 0 7.5 7.5z" />}
    {choice === "light" && (
      <>
        <circle cx="10" cy="10" r="3.25" />
        <path d="M10 2.5v2M10 15.5v2M2.5 10h2M15.5 10h2M4.7 4.7l1.4 1.4M13.9 13.9l1.4 1.4M4.7 15.3l1.4-1.4M13.9 6.1l1.4-1.4" />
      </>
    )}
    {choice === "system" && (
      <>
        <circle cx="10" cy="10" r="6.5" />
        <path d="M10 3.5v13a6.5 6.5 0 0 0 0-13z" fill="currentColor" />
      </>
    )}
  </svg>
);

export const AboutIcon = ({ size = 18 }: IconProps) => (
  <svg {...base(size)}>
    <circle cx="10" cy="10" r="7.25" />
    <path d="M10 9v5M10 6.25v.5" />
  </svg>
);
