//! Takes private-looking data out of text that leaves the app (the diagnostics report).
//!
//! Two passes. Values the host knows to be private (USB serials, device ids, addresses,
//! device names, the user name) are replaced by a stable label, so the same device reads the
//! same way throughout a report. Then the text is scanned for anything that looks like an
//! IPv4 address, a 32-digit hexadecimal id or a user folder, whether or not it was known.

/// Replaces known private values by labels and scans for the general shapes.
#[derive(Debug, Default, Clone)]
pub struct Redactor {
    /// `(value, label)`.
    known: Vec<(String, String)>,
    counters: Vec<(String, usize)>,
}

impl Redactor {
    pub fn new() -> Self {
        Self::default()
    }

    /// Registers a private value. `kind` names what it is (`serial`, `address`, ...); the
    /// label is `<kind-N>`. Values shorter than three characters are left alone, as replacing
    /// them would mangle unrelated text.
    pub fn add(&mut self, kind: &str, value: &str) {
        let value = value.trim();
        if value.chars().count() < 3 || self.known.iter().any(|(known, _)| known.eq_ignore_ascii_case(value)) {
            return;
        }
        let index = match self.counters.iter_mut().find(|(name, _)| name == kind) {
            Some((_, count)) => {
                *count += 1;
                *count
            }
            None => {
                self.counters.push((kind.to_string(), 1));
                1
            }
        };
        self.known.push((value.to_string(), format!("<{kind}-{index}>")));
    }

    /// The text with every known value and every private-looking shape replaced.
    pub fn apply(&self, text: &str) -> String {
        let mut known: Vec<&(String, String)> = self.known.iter().collect();
        // Longest first, so a value that contains another is replaced whole.
        known.sort_by_key(|(value, _)| std::cmp::Reverse(value.len()));
        let mut out = text.to_string();
        for (value, label) in known {
            out = replace_ignoring_case(&out, value, label);
        }
        redact_shapes(&out)
    }
}

fn replace_ignoring_case(text: &str, needle: &str, with: &str) -> String {
    if !needle.is_ascii() {
        return text.replace(needle, with);
    }
    let lower_text = text.to_ascii_lowercase();
    let lower_needle = needle.to_ascii_lowercase();
    let mut out = String::with_capacity(text.len());
    let mut at = 0;
    while let Some(found) = lower_text[at..].find(&lower_needle) {
        out.push_str(&text[at..at + found]);
        out.push_str(with);
        at += found + needle.len();
    }
    out.push_str(&text[at..]);
    out
}

/// Replaces IPv4 addresses (other than loopback and the unspecified address), 32-digit
/// hexadecimal ids and the name in a user folder path.
pub fn redact_shapes(text: &str) -> String {
    let user = redact_user_folders(text);
    let chars: Vec<char> = user.chars().collect();
    let mut out = String::with_capacity(user.len());
    let mut i = 0;
    while i < chars.len() {
        let boundary = i == 0 || !(chars[i - 1].is_ascii_alphanumeric() || chars[i - 1] == '.');
        if boundary {
            if let Some(len) = ipv4_len(&chars[i..]) {
                let address: String = chars[i..i + len].iter().collect();
                if address.starts_with("127.") || address == "0.0.0.0" {
                    out.push_str(&address);
                } else {
                    out.push_str("<address>");
                }
                i += len;
                continue;
            }
            let hex = chars[i..].iter().take_while(|c| c.is_ascii_hexdigit()).count();
            let ends = chars.get(i + hex).map_or(true, |c| !c.is_ascii_alphanumeric());
            if hex == 32 && ends {
                out.push_str("<id>");
                i += hex;
                continue;
            }
        }
        out.push(chars[i]);
        i += 1;
    }
    out
}

/// Length of an IPv4 address at the start of `chars`, when there is one that is not part of
/// a longer dotted number (such as a version `1.2.3.4.5`).
fn ipv4_len(chars: &[char]) -> Option<usize> {
    let mut at = 0;
    for part in 0..4 {
        let digits = chars[at..].iter().take_while(|c| c.is_ascii_digit()).count();
        if digits == 0 || digits > 3 {
            return None;
        }
        let value: u32 = chars[at..at + digits].iter().collect::<String>().parse().ok()?;
        if value > 255 {
            return None;
        }
        at += digits;
        if part < 3 {
            if chars.get(at) != Some(&'.') {
                return None;
            }
            at += 1;
        }
    }
    match chars.get(at) {
        Some(c) if c.is_ascii_alphanumeric() => None,
        Some('.') if chars.get(at + 1).is_some_and(|c| c.is_ascii_digit()) => None,
        _ => Some(at),
    }
}

/// `C:\Users\name\...`, `/Users/name/...` and `/home/name/...` lose the name.
fn redact_user_folders(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    loop {
        let lower = rest.to_ascii_lowercase();
        let found = ["\\users\\", "/users/", "/home/"]
            .iter()
            .filter_map(|marker| lower.find(marker).map(|at| (at, marker.len())))
            .min();
        let Some((at, marker_len)) = found else {
            out.push_str(rest);
            return out;
        };
        let name_start = at + marker_len;
        // `to_ascii_lowercase` keeps byte offsets, so they index `rest` as well.
        out.push_str(&rest[..name_start]);
        let name_len = rest[name_start..]
            .find(|c: char| c == '\\' || c == '/' || c == '"' || c == '\n' || c == '\r')
            .unwrap_or(rest.len() - name_start);
        if name_len > 0 {
            out.push_str("<user>");
        }
        rest = &rest[name_start + name_len..];
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_values_get_stable_labels() {
        let mut redactor = Redactor::new();
        redactor.add("serial", "R52N90ABCDE");
        redactor.add("serial", "emulator-5554");
        redactor.add("serial", "R52N90ABCDE");
        redactor.add("device", "Sofa tablet");
        redactor.add("device", "ab");
        let text = "USB r52n90abcde ready; emulator-5554 offline; Sofa tablet on R52N90ABCDE; ab";
        assert_eq!(
            redactor.apply(text),
            "USB <serial-1> ready; <serial-2> offline; <device-1> on <serial-1>; ab"
        );
    }

    #[test]
    fn a_value_inside_a_longer_one_does_not_split_it() {
        let mut redactor = Redactor::new();
        redactor.add("device", "Tab");
        redactor.add("device", "Tab S8 Ultra");
        assert_eq!(redactor.apply("Tab S8 Ultra and Tab"), "<device-2> and <device-1>");
    }

    #[test]
    fn addresses_ids_and_user_folders_are_found_without_being_known() {
        let text = "dial 192.168.1.20:1445 failed; id 00112233445566778899AABBCCDDEEFF; \
                    adb C:\\Users\\Mars\\AppData\\adb.exe; /home/mars/.config; /Users/mars/x";
        assert_eq!(
            redact_shapes(text),
            "dial <address>:1445 failed; id <id>; adb C:\\Users\\<user>\\AppData\\adb.exe; \
             /home/<user>/.config; /Users/<user>/x"
        );
    }

    #[test]
    fn what_is_not_private_stays() {
        // Loopback, versions, sizes, codes and shorter or longer hex runs are kept.
        for text in [
            "127.0.0.1:53211",
            "0.0.0.0",
            "version 1.2.3.4.5",
            "0.26.1",
            "2560x1600 at 120 Hz",
            "flags 0x7, mask 0x0000001f",
            "sha 00112233445566778899aabbccddeeff00",
            "999.1.1.1",
            "C:\\Program Files\\adb\\adb.exe",
        ] {
            assert_eq!(redact_shapes(text), text);
        }
    }

    #[test]
    fn nothing_known_is_left_in_a_redacted_report() {
        let mut redactor = Redactor::new();
        redactor.add("serial", "SERIAL123");
        redactor.add("address", "fe80::1c2a:3bff:fe4d:5e6f");
        redactor.add("user", "Mars");
        let report = "Device SERIAL123 at fe80::1c2a:3bff:fe4d:5e6f and 10.0.0.7, user Mars, \
                      log C:\\Users\\Mars\\log.txt";
        let redacted = redactor.apply(report);
        for secret in ["SERIAL123", "fe80", "10.0.0.7", "Mars"] {
            assert!(!redacted.contains(secret), "{secret} left in: {redacted}");
        }
    }
}
