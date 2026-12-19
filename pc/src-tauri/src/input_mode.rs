//! The "Input mode" setting: which kinds of input a device is used for (touch, pen, keyboard,
//! mouse and touchpad, macros), for all devices and as a device's own override.
//!
//! It is stored as text, the kinds joined with " + " in a fixed order ("Touch + Pen", the
//! default). The interface chooses the kinds with a multi-select; older files may hold other
//! spellings ("touch+pen", "Touch & Pen", "All", "Pen only"), which `canonical` turns into the
//! stored form. A value that names no kind at all stays "None". The stored text is the value
//! as before: "Touch + Pen" is still exactly "Touch + Pen".

/// The kinds, in the order they are written.
pub const KINDS: [&str; 5] = ["Touch", "Pen", "Keyboard", "Mouse and touchpad", "Macros"];

/// The value when no kind is chosen.
pub const NONE: &str = "None";

/// The default for every device.
pub const DEFAULT: &str = "Touch + Pen";

/// The kinds named by a stored or typed value, in `KINDS` order without repeats. Spellings
/// are matched by word: "touch" (not "touchpad"), "pen", "keyboard"/"keys", "mouse"/"touchpad"
/// /"trackpad", "macro"/"macros"; "all" names every kind; anything else is ignored.
pub fn parse(value: &str) -> Vec<&'static str> {
    let lower = value.to_lowercase();
    let words: Vec<&str> = lower.split(|ch: char| !ch.is_alphanumeric()).filter(|word| !word.is_empty()).collect();
    let mut found = [false; 5];
    for (index, word) in words.iter().enumerate() {
        match *word {
            "all" | "everything" => found = [true; 5],
            // "touch pad" written as two words is the touchpad.
            "touch" if words.get(index + 1) == Some(&"pad") => found[3] = true,
            "touch" | "touchscreen" => found[0] = true,
            "pen" | "stylus" => found[1] = true,
            "keyboard" | "keys" | "key" => found[2] = true,
            "mouse" | "touchpad" | "trackpad" => found[3] = true,
            "macro" | "macros" => found[4] = true,
            _ => {}
        }
    }
    KINDS.iter().zip(found).filter(|(_, on)| *on).map(|(kind, _)| *kind).collect()
}

/// The stored form of a set of kinds.
pub fn format(kinds: &[&str]) -> String {
    let chosen: Vec<&str> = KINDS.iter().copied().filter(|kind| kinds.contains(kind)).collect();
    if chosen.is_empty() {
        NONE.to_string()
    } else {
        chosen.join(" + ")
    }
}

/// Any value in its stored form. An empty value is the default.
pub fn canonical(value: &str) -> String {
    if value.trim().is_empty() {
        return DEFAULT.to_string();
    }
    format(&parse(value))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_default_is_kept_exactly() {
        assert_eq!(canonical("Touch + Pen"), "Touch + Pen");
        assert_eq!(canonical(DEFAULT), DEFAULT);
        assert_eq!(canonical(""), DEFAULT);
    }

    #[test]
    fn older_spellings_become_the_stored_form() {
        for (old, new) in [
            ("touch+pen", "Touch + Pen"),
            ("Touch & Pen", "Touch + Pen"),
            ("Pen, Touch", "Touch + Pen"),
            ("Touch only", "Touch"),
            ("Pen only", "Pen"),
            ("Touch + Pen + Keyboard", "Touch + Pen + Keyboard"),
            ("All", "Touch + Pen + Keyboard + Mouse and touchpad + Macros"),
            ("keyboard and mouse", "Keyboard + Mouse and touchpad"),
            ("Touchpad", "Mouse and touchpad"),
            ("touch pad", "Mouse and touchpad"),
            ("Macro pad", "Macros"),
            ("off", "None"),
            ("None", "None"),
        ] {
            assert_eq!(canonical(old), new, "{old}");
        }
    }

    #[test]
    fn the_stored_form_reads_back_to_the_same_kinds() {
        // Every one of the 32 combinations survives a round trip unchanged.
        for mask in 0u32..32 {
            let kinds: Vec<&str> = KINDS.iter().enumerate().filter(|(bit, _)| mask & (1 << bit) != 0).map(|(_, kind)| *kind).collect();
            let stored = format(&kinds);
            assert_eq!(parse(&stored), kinds, "{stored}");
            assert_eq!(canonical(&stored), stored);
        }
    }
}
