// The "Input mode" setting as kinds (pc/src-tauri/src/input_mode.rs is the host's copy of
// these rules). Stored as the kinds joined with " + " in a fixed order, so "Touch + Pen", the
// default, stays exactly "Touch + Pen"; older spellings are read by word.

export const INPUT_KINDS = ["Touch", "Pen", "Keyboard", "Mouse and touchpad", "Macros"] as const;
export type InputKind = (typeof INPUT_KINDS)[number];

export const INPUT_MODE_NONE = "None";
export const INPUT_MODE_DEFAULT = "Touch + Pen";

/** The kinds a stored or typed value names, in order, without repeats. */
export function parseInputMode(value: string): InputKind[] {
  const words = value
    .toLowerCase()
    .split(/[^\p{L}\p{N}]+/u)
    .filter(Boolean);
  const found = [false, false, false, false, false];
  words.forEach((word, index) => {
    switch (word) {
      case "all":
      case "everything":
        found.fill(true);
        break;
      case "touch":
        if (words[index + 1] === "pad") {
          found[3] = true;
        } else {
          found[0] = true;
        }
        break;
      case "touchscreen":
        found[0] = true;
        break;
      case "pen":
      case "stylus":
        found[1] = true;
        break;
      case "keyboard":
      case "keys":
      case "key":
        found[2] = true;
        break;
      case "mouse":
      case "touchpad":
      case "trackpad":
        found[3] = true;
        break;
      case "macro":
      case "macros":
        found[4] = true;
        break;
      default:
        break;
    }
  });
  return INPUT_KINDS.filter((_, index) => found[index]);
}

/** The stored form of a set of kinds; "None" when there is none. */
export function formatInputMode(kinds: readonly string[]): string {
  const chosen = INPUT_KINDS.filter((kind) => kinds.includes(kind));
  return chosen.length === 0 ? INPUT_MODE_NONE : chosen.join(" + ");
}

/** Any value in its stored form; empty is the default. */
export function canonicalInputMode(value: string | null | undefined): string {
  return !value || !value.trim() ? INPUT_MODE_DEFAULT : formatInputMode(parseInputMode(value));
}

/**
 * What the stored value cannot say about a choice, in plain words, or null. Every combination
 * of kinds has a stored form; only "nothing chosen" needs a word of explanation.
 */
export function inputModeNote(kinds: readonly string[]): string | null {
  return kinds.length === 0 ? "No kind of input is chosen: devices are shown as view only." : null;
}
