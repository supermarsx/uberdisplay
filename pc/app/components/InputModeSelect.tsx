"use client";

// "Input mode" as a choice of kinds: the same control for the host default (Display view) and
// a device's own value (its settings page).

import { MultiSelect } from "./MultiSelect";
import { INPUT_KINDS, formatInputMode, inputModeNote, parseInputMode, type InputKind } from "../lib/inputMode";

const DESCRIPTIONS: Record<InputKind, string> = {
  Touch: "Fingers on the device's screen",
  Pen: "A stylus, with pressure and tilt where the device has them",
  Keyboard: "The device's on-screen or attached keyboard",
  "Mouse and touchpad": "The device's touchpad mode and an attached mouse",
  Macros: "The macro pad's buttons",
};

export function InputModeSelect({
  value,
  onChange,
  disabled,
  "aria-label": ariaLabel,
}: {
  /** The stored value, e.g. "Touch + Pen". */
  value: string;
  /** The new stored value. */
  onChange: (value: string) => void;
  disabled?: boolean;
  "aria-label"?: string;
}) {
  const kinds = parseInputMode(value);
  const note = inputModeNote(kinds);
  return (
    <>
      <MultiSelect<InputKind>
        values={kinds}
        options={INPUT_KINDS.map((kind) => ({ value: kind, label: kind, description: DESCRIPTIONS[kind] }))}
        onChange={(next) => onChange(formatInputMode(next))}
        disabled={disabled}
        placeholder="None"
        aria-label={ariaLabel}
      />
      {note && <span className="field-hint">{note}</span>}
    </>
  );
}
