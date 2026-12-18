# Font credits

The documentation site self-hosts two typefaces, both licensed under the
SIL Open Font License, Version 1.1. Nothing is loaded from an external font host.

| Typeface | Used for | Licence | Files |
| --- | --- | --- | --- |
| Cormorant Garamond | Headings, hero title, section titles, button labels | [OFL-CormorantGaramond.txt](OFL-CormorantGaramond.txt) | `CormorantGaramond.ttf`, `CormorantGaramond-latin.woff2` |
| Inter | Body text, navigation, tables, labels | [OFL-Inter.txt](OFL-Inter.txt) | `Inter.ttf`, `Inter-latin.woff2` |

The `.ttf` files are the original variable fonts, unmodified. The `-latin.woff2`
files are derived from them with fontTools for faster loading: glyphs subset to
Basic Latin, Latin-1 and common punctuation and arrows; Cormorant Garamond limited
to weights 500–700; Inter limited to weights 400–700 with the optical-size axis
fixed at 14. Browsers use the WOFF2 file and fall back to the TTF.
