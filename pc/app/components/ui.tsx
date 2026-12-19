// Small presentational pieces shared by every view. No state, no backend calls.

import { useEffect, useId, useRef, useState, type ReactNode } from "react";
import { FieldLabelContext } from "./Select";

export { Select, type SelectOption } from "./Select";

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
    // One compact band: the title, a short muted line beside it, the actions at the right,
    // and a hairline rule beneath. The eyebrow repeats the navigation, so it is not drawn;
    // it names the band for assistive technology only when it differs from the title.
    <header className="page-header" aria-label={eyebrow !== title ? eyebrow : undefined}>
      <div className="page-header-text">
        <h1 id="page-title" tabIndex={-1}>
          {title}
        </h1>
        {lede && (
          <p className="lede" title={typeof lede === "string" ? lede : undefined}>
            {lede}
          </p>
        )}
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

/**
 * A labelled control. The label wraps the control, and its text has an id that a control
 * which is not a native input (the Select) names itself by.
 */
export function Field({
  label,
  hint,
  wide,
  className,
  children,
}: {
  label: string;
  hint?: ReactNode;
  wide?: boolean;
  className?: string;
  children: ReactNode;
}) {
  const labelId = useId();
  return (
    <label className={`field${wide ? " wide" : ""}${className ? ` ${className}` : ""}`}>
      <span className="field-label" id={labelId}>
        {label}
      </span>
      <FieldLabelContext.Provider value={labelId}>{children}</FieldLabelContext.Provider>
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

/**
 * The app's tick box: a real checkbox input (so it is focusable, labelled and announced as
 * one) drawn as an engraved square with a tick that draws itself in. `indeterminate` shows a
 * dash: some, not all.
 */
export function Check({
  label,
  checked,
  indeterminate,
  disabled,
  title,
  onChange,
}: {
  label: ReactNode;
  checked: boolean;
  indeterminate?: boolean;
  disabled?: boolean;
  /** Why it is disabled, or what it does: shown on hover. */
  title?: string;
  onChange: (checked: boolean) => void;
}) {
  const input = useRef<HTMLInputElement>(null);
  useEffect(() => {
    if (input.current) {
      input.current.indeterminate = Boolean(indeterminate) && !checked;
    }
  }, [indeterminate, checked]);
  return (
    <label className="check" title={title}>
      <span className="check-box">
        <input
          ref={input}
          type="checkbox"
          checked={checked}
          disabled={disabled}
          aria-checked={indeterminate && !checked ? "mixed" : undefined}
          onChange={(event) => onChange(event.target.checked)}
        />
        <svg viewBox="0 0 16 16" aria-hidden="true">
          <path className="check-tick" d="M3.5 8.5l3 3 6-7" pathLength={1} />
          <path className="check-dash" d="M4 8h8" pathLength={1} />
        </svg>
      </span>
      <span className="check-label">{label}</span>
    </label>
  );
}

/** An on/off switch: a checkbox announced as a switch, drawn as a short engraved track. */
export function Switch({
  label,
  checked,
  disabled,
  title,
  onChange,
}: {
  label: ReactNode;
  checked: boolean;
  disabled?: boolean;
  title?: string;
  onChange: (checked: boolean) => void;
}) {
  return (
    <label className="switch" title={title}>
      <input type="checkbox" role="switch" checked={checked} disabled={disabled} onChange={(event) => onChange(event.target.checked)} />
      <span className="switch-track" aria-hidden="true">
        <span className="switch-thumb" />
      </span>
      <span className="check-label">{label}</span>
    </label>
  );
}

/** One round radio button with its label. Use the same `name` for the buttons of a group. */
export function Radio({
  label,
  name,
  value,
  checked,
  disabled,
  onChange,
}: {
  label: ReactNode;
  name: string;
  value: string;
  checked: boolean;
  disabled?: boolean;
  onChange: (value: string) => void;
}) {
  return (
    <label className="radio">
      <input type="radio" name={name} value={value} checked={checked} disabled={disabled} onChange={() => onChange(value)} />
      <span className="radio-dot" aria-hidden="true" />
      <span className="check-label">{label}</span>
    </label>
  );
}

/** A choice of a few values drawn as joined plates. Radio buttons underneath. */
export function Segmented<V extends string>({
  name,
  value,
  options,
  disabled,
  onChange,
}: {
  name: string;
  value: V;
  options: Array<{ value: V; label: string; disabled?: boolean; title?: string }>;
  disabled?: boolean;
  onChange: (value: V) => void;
}) {
  return (
    <div className="segmented">
      {options.map((option) => (
        <label key={option.value} title={option.title}>
          <input
            type="radio"
            name={name}
            value={option.value}
            checked={value === option.value}
            disabled={disabled || option.disabled}
            onChange={() => onChange(option.value)}
          />
          {option.label}
        </label>
      ))}
    </div>
  );
}

/**
 * A range slider with the filled part drawn in gold. `onChange` follows the thumb;
 * `onCommit` fires once when the thumb is let go (use it to save).
 */
export function Slider({
  value,
  min,
  max,
  step = 1,
  disabled,
  onChange,
  onCommit,
  "aria-label": ariaLabel,
  valueText,
}: {
  value: number;
  min: number;
  max: number;
  step?: number;
  disabled?: boolean;
  onChange: (value: number) => void;
  onCommit?: (value: number) => void;
  "aria-label"?: string;
  /** What a screen reader says for the value, such as "40 percent". */
  valueText?: string;
}) {
  const fill = max > min ? Math.min(100, Math.max(0, ((value - min) / (max - min)) * 100)) : 0;
  return (
    <input
      className="slider"
      type="range"
      min={min}
      max={max}
      step={step}
      value={value}
      disabled={disabled}
      aria-label={ariaLabel}
      aria-valuetext={valueText}
      style={{ ["--fill" as string]: `${fill}%` }}
      onChange={(event) => onChange(Number(event.target.value))}
      onPointerUp={(event) => onCommit?.(Number((event.target as HTMLInputElement).value))}
      onKeyUp={(event) => onCommit?.(Number((event.target as HTMLInputElement).value))}
      onBlur={(event) => onCommit?.(Number(event.target.value))}
    />
  );
}

/**
 * A number box with the app's own step buttons. Typing is free; the value is clamped and
 * handed to `onCommit` on Enter, on leaving the box, or on a step. An empty or unreadable
 * entry goes back to the last value.
 */
export function NumberField({
  value,
  min,
  max,
  step = 1,
  disabled,
  placeholder,
  invalid,
  onCommit,
  "aria-label": ariaLabel,
}: {
  value: number | null;
  min: number;
  max: number;
  step?: number;
  disabled?: boolean;
  placeholder?: string;
  invalid?: boolean;
  /** `null` only when the box was emptied and `value` may be null (a "follow the default" box). */
  onCommit: (value: number | null) => void;
  "aria-label"?: string;
}) {
  const [draft, setDraft] = useState<string | null>(null);
  const decimals = (String(step).split(".")[1] ?? "").length;
  const tidy = (next: number) => Number(Math.min(max, Math.max(min, next)).toFixed(decimals));
  const commit = (text: string | null) => {
    if (text === null) {
      return;
    }
    setDraft(null);
    if (text.trim() === "") {
      if (value !== null && placeholder !== undefined) {
        onCommit(null);
      }
      return;
    }
    const parsed = Number(text);
    if (Number.isNaN(parsed)) {
      return;
    }
    const next = tidy(parsed);
    if (next !== value) {
      onCommit(next);
    }
  };
  const nudge = (direction: 1 | -1) => {
    const from = draft !== null && draft.trim() !== "" && !Number.isNaN(Number(draft)) ? Number(draft) : value ?? min;
    const next = tidy(from + direction * step);
    setDraft(null);
    if (next !== value) {
      onCommit(next);
    }
  };
  return (
    <span className={`number-field${disabled ? " disabled" : ""}`}>
      <input
        className="input"
        type="text"
        inputMode="decimal"
        role="spinbutton"
        aria-valuemin={min}
        aria-valuemax={max}
        aria-valuenow={value ?? undefined}
        aria-label={ariaLabel}
        aria-invalid={invalid || undefined}
        autoComplete="off"
        spellCheck={false}
        disabled={disabled}
        placeholder={placeholder}
        value={draft ?? (value === null ? "" : String(value))}
        onChange={(event) => setDraft(event.target.value)}
        onBlur={() => commit(draft)}
        onKeyDown={(event) => {
          if (event.key === "Enter") {
            event.preventDefault();
            commit(draft);
          } else if (event.key === "ArrowUp" || event.key === "ArrowDown") {
            event.preventDefault();
            nudge(event.key === "ArrowUp" ? 1 : -1);
          } else if (event.key === "Escape" && draft !== null) {
            event.stopPropagation();
            setDraft(null);
          }
        }}
      />
      <span className="number-steps" aria-hidden="true">
        <button type="button" tabIndex={-1} disabled={disabled || (value !== null && value >= max)} onClick={() => nudge(1)}>
          <svg viewBox="0 0 10 6" width="10" height="6">
            <path d="M1 5l4-4 4 4" fill="none" stroke="currentColor" strokeWidth="1.4" strokeLinecap="round" strokeLinejoin="round" />
          </svg>
        </button>
        <button type="button" tabIndex={-1} disabled={disabled || (value !== null && value <= min)} onClick={() => nudge(-1)}>
          <svg viewBox="0 0 10 6" width="10" height="6">
            <path d="M1 1l4 4 4-4" fill="none" stroke="currentColor" strokeWidth="1.4" strokeLinecap="round" strokeLinejoin="round" />
          </svg>
        </button>
      </span>
    </span>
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
