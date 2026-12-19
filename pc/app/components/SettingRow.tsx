"use client";

// One setting, drawn the same way everywhere: its label and a line of help on the left, the
// control in the middle, and on the right whether it follows the default ("Default (value)")
// or has a value of its own ("Overridden") with a control that puts it back.
//
// Rows hide themselves when the page is filtered: by the search text, or to the settings
// that are overridden.

import { createContext, useContext, useId, type ReactNode } from "react";
import { FieldLabelContext } from "./Select";

export type SettingsFilterValue = {
  /** Lower-case search text; empty shows everything. */
  query: string;
  onlyOverridden: boolean;
};

export const SettingsFilter = createContext<SettingsFilterValue>({ query: "", onlyOverridden: false });

/** Whether a row with these words is shown under the current filter. */
export function useRowVisible(words: string, overridden: boolean | undefined): boolean {
  const filter = useContext(SettingsFilter);
  if (filter.onlyOverridden && overridden !== true) {
    return false;
  }
  return filter.query === "" || words.toLowerCase().includes(filter.query);
}

export function SettingRow({
  label,
  help,
  children,
  overridden,
  defaultText,
  onReset,
  busy,
  below,
  keywords,
  defaultWord = "Default",
  overriddenWord = "Overridden",
}: {
  label: string;
  /** One line that says what the setting does. */
  help?: ReactNode;
  /** The control. It is named by the label through `FieldLabelContext` or its own aria-label. */
  children: ReactNode;
  /** `undefined` where there is no default to follow (the host defaults, device-only settings). */
  overridden?: boolean;
  /** The default value in words, shown as "Default (value)". */
  defaultText?: string;
  onReset?: () => void;
  busy?: boolean;
  /** Anything that belongs to the row and needs its full width: a graph, a note, a second control. */
  below?: ReactNode;
  /** Extra words the search should find this row by. */
  keywords?: string;
  defaultWord?: string;
  overriddenWord?: string;
}) {
  const labelId = useId();
  const visible = useRowVisible(`${label} ${typeof help === "string" ? help : ""} ${keywords ?? ""}`, overridden);
  if (!visible) {
    return null;
  }
  return (
    <div className={`srow${overridden ? " overridden" : ""}`} role="group" aria-labelledby={labelId}>
      <div className="srow-text">
        <span className="srow-label" id={labelId}>
          {label}
        </span>
        {help && <span className="srow-help">{help}</span>}
      </div>
      <div className="srow-control">
        <FieldLabelContext.Provider value={labelId}>{children}</FieldLabelContext.Provider>
      </div>
      <div className="srow-state">
        {overridden === true && (
          <>
            <span className="srow-mark over">{overriddenWord}</span>
            <button
              className="button small quiet"
              type="button"
              disabled={busy}
              onClick={onReset}
              aria-label={`Reset ${label} to the default${defaultText ? ` (${defaultText})` : ""}`}
              title={defaultText ? `Back to the default: ${defaultText}` : "Back to the default"}
            >
              Reset
            </button>
          </>
        )}
        {overridden === false && (
          <span className="srow-mark">
            {defaultWord}
            {defaultText ? ` (${defaultText})` : ""}
          </span>
        )}
      </div>
      {below && <div className="srow-below">{below}</div>}
    </div>
  );
}

/** A plain line of information between settings. It is hidden while the page is filtered. */
export function SettingNote({ children, error }: { children: ReactNode; error?: boolean }) {
  const filter = useContext(SettingsFilter);
  if (filter.query !== "" || filter.onlyOverridden) {
    return null;
  }
  // A div, not a p: notes may hold lists and metric blocks, which a paragraph cannot contain.
  return <div className={`note${error ? " error" : ""}`}>{children}</div>;
}

/** A group of rows. Shows "nothing here matches" when the filter hides all of them (CSS). */
export function SettingRows({ children }: { children: ReactNode }) {
  return (
    <div className="srows">
      {children}
      <p className="note srows-empty">No setting here matches.</p>
    </div>
  );
}
