// Small presentational pieces shared by every view. No state, no backend calls.

import { useId, type ReactNode } from "react";

export type Tone = "ok" | "warn" | "danger" | "busy" | "idle";

/** A dot plus text, so colour is never the only signal. */
export function Status({ tone, children }: { tone: Tone; children: ReactNode }) {
  return (
    <span className="status">
      {tone === "busy" ? <Hourglass size={16} /> : <span className={`dot ${tone}`} aria-hidden="true" />}
      <span>{children}</span>
    </span>
  );
}

export function PageHeader({
  eyebrow,
  title,
  lede,
  children,
}: {
  eyebrow: string;
  title: string;
  lede?: ReactNode;
  children?: ReactNode;
}) {
  return (
    <header className="page-header">
      <div className="page-header-text">
        <p className="eyebrow">{eyebrow}</p>
        <h1 id="page-title" tabIndex={-1}>
          {title}
        </h1>
        {lede && <p className="lede">{lede}</p>}
      </div>
      {children && <div className="page-actions">{children}</div>}
    </header>
  );
}

export function Card({
  title,
  subtitle,
  actions,
  className,
  busy,
  children,
}: {
  title: string;
  subtitle?: ReactNode;
  actions?: ReactNode;
  className?: string;
  busy?: boolean;
  children: ReactNode;
}) {
  return (
    <section className={`card${className ? ` ${className}` : ""}`} aria-busy={busy || undefined}>
      <div className="card-header">
        <div>
          <h2>{title}</h2>
          {subtitle && <p>{subtitle}</p>}
        </div>
        {actions && <div className="actions">{actions}</div>}
      </div>
      {children}
    </section>
  );
}

/** A labelled control. The label wraps the control, so no ids are needed. */
export function Field({
  label,
  hint,
  wide,
  children,
}: {
  label: string;
  hint?: ReactNode;
  wide?: boolean;
  children: ReactNode;
}) {
  return (
    <label className={`field${wide ? " wide" : ""}`}>
      <span className="field-label">{label}</span>
      {children}
      {hint && <span className="field-hint">{hint}</span>}
    </label>
  );
}

/** A group of checkboxes under one legend. */
export function FieldGroup({
  label,
  hint,
  wide,
  children,
}: {
  label: string;
  hint?: ReactNode;
  wide?: boolean;
  children: ReactNode;
}) {
  return (
    <fieldset className={`field${wide ? " wide" : ""}`}>
      <legend>{label}</legend>
      <div className="checks">{children}</div>
      {hint && <span className="field-hint">{hint}</span>}
    </fieldset>
  );
}

export function Check({
  label,
  checked,
  disabled,
  onChange,
}: {
  label: string;
  checked: boolean;
  disabled?: boolean;
  onChange: (checked: boolean) => void;
}) {
  return (
    <label className="check">
      <input
        type="checkbox"
        checked={checked}
        disabled={disabled}
        onChange={(event) => onChange(event.target.checked)}
      />
      {label}
    </label>
  );
}

export function Metrics({ children }: { children: ReactNode }) {
  return <dl className="metrics">{children}</dl>;
}

export function Metric({ label, hint, children }: { label: string; hint?: ReactNode; children: ReactNode }) {
  return (
    <div className="metric">
      <dt>{label}</dt>
      <dd>
        {children}
        {hint && <small>{hint}</small>}
      </dd>
    </div>
  );
}

export function EmptyState({
  title,
  children,
  actions,
}: {
  title: string;
  children?: ReactNode;
  actions?: ReactNode;
}) {
  return (
    <div className="empty">
      <h3>{title}</h3>
      {children && <p>{children}</p>}
      {actions && <div className="actions">{actions}</div>}
    </div>
  );
}

/**
 * The app's busy indicator: a sand timer. The sand drains from the top bulb into the bottom
 * one, then the glass turns over (2.4 s a cycle). Pure SVG and CSS; it takes the text colour
 * unless `gold`. With reduced motion it stands still, half run.
 *
 * Proportions shared with the Android app: viewBox 0 0 24 24, frame bars at y=3 and y=21,
 * bulbs meeting at a 2-unit neck in the centre. Below 24 px the posts and finials are left
 * out so the outline stays crisp.
 *
 * With `label` it is a status of its own; without, it is decoration next to text that
 * already says what is happening.
 */
export function Hourglass({ size = 16, label, gold = true }: { size?: number; label?: string; gold?: boolean }) {
  const detailed = size >= 24;
  const id = useId();
  const stroke = size >= 48 ? 0.9 : size >= 24 ? 1.1 : 1.5;
  return (
    <svg
      className={`hourglass${gold ? " gold" : ""}`}
      width={size}
      height={size}
      viewBox="0 0 24 24"
      fill="none"
      stroke="currentColor"
      strokeWidth={stroke}
      strokeLinecap="round"
      strokeLinejoin="round"
      role={label ? "status" : undefined}
      aria-label={label}
      aria-hidden={label ? undefined : true}
    >
      <defs>
        <clipPath id={`${id}-top`}>
          <path d="M7.5 4 C7.5 8.5 11 10 11 12 H13 C13 10 16.5 8.5 16.5 4 Z" />
        </clipPath>
        <clipPath id={`${id}-bottom`}>
          <path d="M11 12 C11 14 7.5 15.5 7.5 20 H16.5 C16.5 15.5 13 14 13 12 Z" />
        </clipPath>
      </defs>
      <g className="hourglass-turn">
        {/* The sand: what is left above, the thin stream, and the pile below. */}
        <g clipPath={`url(#${id}-top)`} stroke="none" fill="currentColor">
          <rect className="hourglass-sand-top" x="7" y="6" width="10" height="7" />
        </g>
        <path className="hourglass-stream" d="M12 12 V19.5" strokeWidth={stroke * 0.6} />
        <g clipPath={`url(#${id}-bottom)`} stroke="none" fill="currentColor">
          <rect className="hourglass-sand-bottom" x="7" y="14" width="10" height="7" />
        </g>
        {/* The two bulbs. */}
        <path d="M7.5 4 C7.5 8.5 11 10 11 12 C11 14 7.5 15.5 7.5 20 M16.5 4 C16.5 8.5 13 10 13 12 C13 14 16.5 15.5 16.5 20" />
        {/* The frame: a bar above and below, and on larger sizes turned posts with finials. */}
        <path d="M5 3 H19 M5 21 H19" strokeWidth={stroke * 1.35} />
        {detailed && (
          <>
            <path d="M5.6 3.6 V20.4 M18.4 3.6 V20.4" strokeWidth={stroke * 0.7} />
            <path d="M5 8.2 H6.2 M5 12 H6.2 M5 15.8 H6.2 M17.8 8.2 H19 M17.8 12 H19 M17.8 15.8 H19" strokeWidth={stroke * 0.7} />
            <circle cx="5" cy="1.9" r="0.55" fill="currentColor" stroke="none" />
            <circle cx="19" cy="1.9" r="0.55" fill="currentColor" stroke="none" />
            <circle cx="5" cy="22.1" r="0.55" fill="currentColor" stroke="none" />
            <circle cx="19" cy="22.1" r="0.55" fill="currentColor" stroke="none" />
          </>
        )}
      </g>
    </svg>
  );
}

export function Loading({ children = "Loading", size = 24 }: { children?: ReactNode; size?: number }) {
  return (
    <p className="loading" role="status">
      <Hourglass size={size} />
      {children}
    </p>
  );
}
