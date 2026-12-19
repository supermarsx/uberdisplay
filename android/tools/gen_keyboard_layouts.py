#!/usr/bin/env python3
"""Regenerates the key legends of the on-screen PC keyboard for every keyboard language.

The legends are not typed by hand. They come from two upstream projects:

  Unicode CLDR 43 keyboard data (Unicode licence)
      https://unicode.org/Public/cldr/43/cldr-keyboards-43.0.zip
      Unpack it; the folder that holds `keyboards/` and `LICENSE.txt` is --cldr.
      CLDR 43 is the last release with the per-platform keyboard charts; the `windows`
      charts describe the layouts Windows itself ships, which is what the PC uses.

  xkeyboard-config (MIT/X11-style licences, file COPYING)
      https://gitlab.freedesktop.org/xkeyboard-config/xkeyboard-config/-/raw/master/symbols/us
      https://gitlab.freedesktop.org/xkeyboard-config/xkeyboard-config/-/raw/master/symbols/fr
      https://gitlab.freedesktop.org/xkeyboard-config/xkeyboard-config/-/raw/master/COPYING
      Put the three files in one folder; that folder is --xkb. Only the layouts Windows
      has no chart for come from here: Colemak, Colemak-DH, Workman and BEPO.

Run (the downloads are data, so Python is started isolated):

    python -I android/tools/gen_keyboard_layouts.py --cldr <folder> --xkb <folder>

It writes

    app/src/main/assets/keyboard/layouts.txt          every layout, one compact text file
    app/src/main/assets/licenses/Unicode-CLDR.txt     the licence shipped with the CLDR data
    app/src/main/assets/licenses/xkeyboard-config.txt the COPYING file of xkeyboard-config

The raw downloads are not kept in the repository. `gen_libraries.py` lists both sources in
Settings > Advanced > Open-source libraries.

What is written by hand in this file, and nothing else: the list of layouts to take (LAYOUTS:
id, English name, native name, source chart), which device languages and which Windows
layout ids (KLID) each one answers to, and the physical board (ISO, JIS, ABNT) where the
chart alone cannot tell.

File format (UTF-8, tab separated, one record per line):

    @  id  physical  flags  name  detail  keywords  locales  klids  source  code  group
    g  group ...          the picker's headings, in the order they are listed
    k  position  base  shift  altgr  shift+altgr  dead
    x  from  to

`physical` is ansi, iso, jis or abnt. `flags` is a comma list: `altgr` when the right Alt key
selects a third level, `ime-ja`, `ime-ko`, `ime-zh` for layouts that work through an input
method on the PC, `apple` for macOS charts, whose third level is on either Option key. `code` is
the short code shown on the keyboard's language key, `group` the picker heading. `position` is the ISO 9995 grid code (E00 is the key left of 1, D01 is Q on
a US board, C12 the key with scan code 0x2B, B00 the extra ISO key next to the left Shift,
B11 and E13 the extra ABNT and JIS keys). `dead` is a hex digit with one bit per level that is
a dead key. An `x` line is a dead-key combination whose result is not what Unicode
composition of the two gives; the device applies these first. `\\u{HEX}` escapes characters
that do not show on their own (controls, spaces, combining marks) and the backslash.
"""
import argparse
import os
import re
import sys
import unicodedata
import xml.etree.ElementTree as ET

HERE = os.path.dirname(os.path.abspath(__file__))
ANDROID = os.path.dirname(HERE)
ASSETS = os.path.join(ANDROID, "app", "src", "main", "assets")

W = "windows/"
LATAM = ("es-419 es-MX es-AR es-CO es-CL es-PE es-VE es-EC es-GT es-CU es-BO es-DO es-HN es-PY "
         "es-SV es-NI es-CR es-PA es-UY es-PR es-US")

# id, English name, detail (native name and family), source, device locales, Windows KLIDs,
# then optional settings: physical=..., ime=..., keywords=...
# A source is a CLDR chart path below keyboards/, or "xkb:<file>:<section>".
LAYOUTS = [
    ("us", "English (US)", "QWERTY", W + "en-t-k0-windows.xml", "en", "00000409"),
    ("us-intl", "English (US, International)", "QWERTY with dead keys", W + "en-t-k0-windows-extended.xml",
     # Windows sets up the Netherlands with US International, not with the Dutch board.
     "nl", "00020409", "physical=ansi"),
    ("gb", "English (UK)", "British QWERTY", W + "en-GB-t-k0-windows.xml", "en-GB", "00000809"),
    ("ie", "Irish", "Gaeilge", W + "ga-t-k0-windows.xml", "ga en-IE", "00001809"),
    ("ca-multi", "Canadian Multilingual Standard", "CSA, Canada", W + "fr-CA-t-k0-windows.xml", "", "00011009"),
    ("ca-fr", "Canadian French", "Fran\u00e7ais (Canada)", W + "fr-CA-t-k0-windows-var.xml", "fr-CA", "00001009"),
    ("us-dvorak", "English (US, Dvorak)", "Dvorak", W + "en-t-k0-windows-dvorak.xml", "", "00010409"),
    ("us-dvorak-l", "English (US, Dvorak for the left hand)", "Dvorak left", W + "en-t-k0-windows-dvorakl.xml",
     "", "00030409"),
    ("us-dvorak-r", "English (US, Dvorak for the right hand)", "Dvorak right", W + "en-t-k0-windows-dvorakr.xml",
     "", "00040409"),
    ("us-colemak", "English (US, Colemak)", "Colemak", "xkb:us:colemak", "", "", "physical=ansi"),
    ("us-colemak-dh", "English (US, Colemak-DH)", "Colemak-DH, Colemak mod DH", "xkb:us:colemak_dh", "", "",
     "physical=ansi"),
    ("us-workman", "English (US, Workman)", "Workman", "xkb:us:workman", "", "", "physical=ansi"),
    ("de", "German", "Deutsch, QWERTZ", W + "de-t-k0-windows.xml", "de", "00000407"),
    ("de-ch", "German (Switzerland)", "Schweiz, QWERTZ", W + "de-CH-t-k0-windows.xml", "de-CH de-LI gsw", "00000807"),
    # Windows has no separate Austrian chart: Austria uses the German one.
    ("de-at", "German (Austria)", "\u00d6sterreich, QWERTZ", W + "de-t-k0-windows.xml", "de-AT", ""),
    ("fr", "French", "Fran\u00e7ais, AZERTY", W + "fr-t-k0-windows.xml", "fr", "0000040c"),
    ("fr-be", "French (Belgium)", "Belgique, AZERTY", W + "fr-BE-t-k0-windows.xml", "fr-BE", "0000080c"),
    ("fr-bepo", "French (B\u00c9PO)", "B\u00c9PO, bepo", "xkb:fr:bepo", "", "", "physical=iso"),
    ("fr-ch", "French (Switzerland)", "Suisse, QWERTZ", W + "fr-CH-t-k0-windows.xml", "fr-CH", "0000100c"),
    ("es", "Spanish", "Espa\u00f1ol", W + "es-t-k0-windows.xml", "es", "0000040a"),
    ("es-latam", "Spanish (Latin America)", "Latinoam\u00e9rica", W + "es-419-t-k0-windows.xml", LATAM, "0000080a"),
    ("pt", "Portuguese (Portugal)", "Portugu\u00eas", W + "pt-PT-t-k0-windows.xml", "pt-PT pt-AO pt-MZ", "00000816"),
    ("pt-br", "Portuguese (Brazil, ABNT2)", "Brasil, ABNT2", W + "pt-t-k0-windows-var.xml", "pt pt-BR",
     "00010416", "physical=abnt"),
    ("it", "Italian", "Italiano", W + "it-t-k0-windows.xml", "it", "00000410"),
    ("nl", "Dutch", "Nederlands", W + "nl-t-k0-windows.xml", "", "00000413"),
    ("be", "Belgian (period)", "Belgi\u00eb, AZERTY", W + "nl-BE-t-k0-windows-var.xml", "nl-BE", "00000813"),
    ("da", "Danish", "Dansk", W + "da-t-k0-windows.xml", "da", "00000406"),
    ("no", "Norwegian", "Norsk", W + "nb-t-k0-windows.xml", "nb nn no", "00000414"),
    ("sv", "Swedish", "Svenska", W + "sv-t-k0-windows.xml", "sv", "0000041d"),
    ("fi", "Finnish", "Suomi", W + "fi-t-k0-windows.xml", "fi", "0000040b"),
    ("is", "Icelandic", "\u00cdslenska", W + "is-t-k0-windows.xml", "is", "0000040f"),
    ("fo", "Faroese", "F\u00f8royskt", W + "fo-t-k0-windows.xml", "fo", "00000438"),
    ("pl", "Polish (programmers)", "Polski", W + "pl-t-k0-windows-extended.xml", "pl", "00000415"),
    ("pl-214", "Polish (214)", "Polski, QWERTZ", W + "pl-t-k0-windows.xml", "", "00010415"),
    ("cs", "Czech (QWERTZ)", "\u010ce\u0161tina", W + "cs-t-k0-windows.xml", "cs", "00000405"),
    ("cs-qwerty", "Czech (QWERTY)", "\u010ce\u0161tina", W + "cs-t-k0-windows-qwerty.xml", "", "00010405"),
    ("sk", "Slovak", "Sloven\u010dina, QWERTZ", W + "sk-t-k0-windows.xml", "sk", "0000041b"),
    ("sk-qwerty", "Slovak (QWERTY)", "Sloven\u010dina", W + "sk-t-k0-windows-qwerty.xml", "", "0001041b"),
    ("hu", "Hungarian", "Magyar, QWERTZ", W + "hu-t-k0-windows.xml", "hu", "0000040e"),
    ("ro", "Romanian (standard)", "Rom\u00e2n\u0103", W + "ro-t-k0-windows.xml", "ro", "00010418"),
    # Windows uses one chart for Croatian and Slovenian.
    ("hr", "Croatian", "Hrvatski, QWERTZ", W + "sl-t-k0-windows.xml", "hr", "0000041a"),
    ("sl", "Slovenian", "Sloven\u0161\u010dina, QWERTZ", W + "sl-t-k0-windows.xml", "sl", "00000424"),
    ("sr-latn", "Serbian (Latin)", "Srpski, QWERTZ", W + "sr-Latn-t-k0-windows.xml", "sr-Latn", "0000081a"),
    ("sr", "Serbian (Cyrillic)", "\u0421\u0440\u043f\u0441\u043a\u0438", W + "sr-t-k0-windows.xml", "sr", "00000c1a"),
    ("mk", "Macedonian", "\u041c\u0430\u043a\u0435\u0434\u043e\u043d\u0441\u043a\u0438", W + "mk-t-k0-windows.xml",
     "mk", ""),
    ("bg", "Bulgarian", "\u0411\u044a\u043b\u0433\u0430\u0440\u0441\u043a\u0438", W + "bg-t-k0-windows.xml", "bg",
     "00030402"),
    ("ru", "Russian", "\u0420\u0443\u0441\u0441\u043a\u0438\u0439, \u0419\u0426\u0423\u041a\u0415\u041d",
     W + "ru-t-k0-windows.xml", "ru", "00000419"),
    ("ua", "Ukrainian", "\u0423\u043a\u0440\u0430\u0457\u043d\u0441\u044c\u043a\u0430", W + "uk-t-k0-windows.xml",
     "uk", "00000422"),
    ("by", "Belarusian", "\u0411\u0435\u043b\u0430\u0440\u0443\u0441\u043a\u0430\u044f", W + "be-t-k0-windows.xml",
     "be", "00000423"),
    ("kk", "Kazakh", "\u049a\u0430\u0437\u0430\u049b\u0448\u0430", W + "kk-t-k0-windows.xml", "kk", "0000043f",
     "physical=ansi"),
    ("gr", "Greek", "\u0395\u03bb\u03bb\u03b7\u03bd\u03b9\u03ba\u03ac", W + "el-t-k0-windows.xml", "el", "00000408"),
    ("tr", "Turkish Q", "T\u00fcrk\u00e7e Q", W + "tr-t-k0-windows.xml", "tr", "0000041f"),
    ("tr-f", "Turkish F", "T\u00fcrk\u00e7e F", W + "tr-t-k0-windows-legacy.xml", "", "0001041f"),
    ("il", "Hebrew", "\u05e2\u05d1\u05e8\u05d9\u05ea", W + "he-t-k0-windows.xml", "he iw", "0000040d"),
    ("ar", "Arabic (101)", "\u0627\u0644\u0639\u0631\u0628\u064a\u0629", W + "ar-t-k0-windows.xml", "ar",
     "00000401"),
    ("fa", "Persian", "\u0641\u0627\u0631\u0633\u06cc", W + "fa-t-k0-windows.xml", "fa", "00000429"),
    ("ur", "Urdu", "\u0627\u0631\u062f\u0648", W + "ur-t-k0-windows.xml", "ur", "00000420"),
    ("hi", "Hindi (Devanagari InScript)", "\u0939\u093f\u0928\u094d\u0926\u0940", W + "hi-t-k0-windows.xml",
     "hi", "00000439"),
    ("bn", "Bengali (InScript)", "\u09ac\u09be\u0982\u09b2\u09be", W + "bn-t-k0-windows.xml", "bn", ""),
    ("ta", "Tamil", "\u0ba4\u0bae\u0bbf\u0bb4\u0bcd", W + "ta-t-k0-windows.xml", "ta", "00000449"),
    ("th", "Thai (Kedmanee)", "\u0e44\u0e17\u0e22", W + "th-t-k0-windows.xml", "th", "0000041e"),
    ("vi", "Vietnamese", "Ti\u1ebfng Vi\u1ec7t", W + "vi-t-k0-windows.xml", "vi", "0000042a"),
    # The Windows chart for Japanese is the 101-key fallback; the JIS board is in the Chrome OS set.
    ("jp", "Japanese (JIS)", "\u65e5\u672c\u8a9e, 106/109", "chromeos/ja-t-k0-chromeos.xml", "ja", "00000411",
     "physical=jis", "ime=ja"),
    ("kr", "Korean", "\ud55c\uad6d\uc5b4, Hangul and Hanja keys", W + "ko-t-k0-windows.xml", "ko", "00000412",
     "ime=ko"),
    ("zh", "Chinese (Simplified, US keys)", "\u4e2d\u6587, Pinyin", W + "zh-t-k0-windows.xml", "zh", "00000804",
     "ime=zh"),
    ("zh-hant", "Chinese (Traditional, US keys)", "\u4e2d\u6587, Zhuyin, Cangjie", W + "zh-Hant-t-k0-windows.xml",
     "zh-TW zh-HK zh-MO zh-Hant", "00000404", "ime=zh"),
    ("et", "Estonian", "Eesti", W + "et-t-k0-windows.xml", "et", "00000425"),
    ("lv", "Latvian (QWERTY)", "Latvie\u0161u", W + "lv-t-k0-windows-qwerty.xml", "lv", "00010426",
     "physical=ansi"),
    ("lt", "Lithuanian", "Lietuvi\u0173", W + "lt-t-k0-windows.xml", "lt", "00010427"),
    ("sq", "Albanian", "Shqip, QWERTZ", W + "sq-t-k0-windows.xml", "sq", "0000041c"),
    ("mt", "Maltese (48-key)", "Malti", W + "mt-t-k0-windows.xml", "mt", ""),
    ("lb", "Luxembourgish", "L\u00ebtzebuergesch, QWERTZ", W + "lb-t-k0-windows.xml", "lb", "0000046e"),
    ("hy", "Armenian (Eastern)", "\u0540\u0561\u0575\u0565\u0580\u0565\u0576", W + "hy-t-k0-windows-legacy.xml",
     "hy", "0000042b"),
    ("ka", "Georgian", "\u10e5\u10d0\u10e0\u10d7\u10e3\u10da\u10d8", W + "ka-t-k0-windows-legacy.xml", "ka",
     "00000437"),
    # More national layouts, all from the CLDR Windows charts.
    ("gb-ext", "English (UK, extended) / Welsh", "Cymraeg", W + "en-GB-t-k0-windows-extended.xml", "cy", "00000452"),
    ("gd", "Scottish Gaelic", "G\u00e0idhlig", W + "gd-t-k0-windows.xml", "gd", ""),
    ("be-comma", "Belgian (comma)", "Belgi\u00eb, AZERTY", W + "nl-BE-t-k0-windows.xml", "", "0001080c"),
    ("pt-br-abnt", "Portuguese (Brazil, ABNT)", "Brasil, ABNT", W + "pt-t-k0-windows.xml", "", "00000416"),
    ("it-142", "Italian (142)", "Italiano", W + "it-t-k0-windows-var.xml", "", "00010410"),
    ("se-no", "Sami (Norway)", "S\u00e1megiella", W + "se-t-k0-windows.xml", "se", ""),
    ("se-fi", "Sami (Finland and Sweden)", "S\u00e1megiella", W + "se-SE-t-k0-windows.xml", "se-FI se-SE smn sms", ""),
    ("kl", "Greenlandic", "Kalaallisut", W + "kl-t-k0-windows.xml", "kl", ""),
    ("hu-101", "Hungarian (101 keys)", "Magyar, QWERTY", W + "hu-t-k0-windows-101key.xml", "", "0001040e"),
    ("cs-prog", "Czech (programmers)", "\u010ce\u0161tina", W + "cs-t-k0-windows-extended.xml", "", "00020405"),
    ("ro-prog", "Romanian (programmers)", "Rom\u00e2n\u0103", W + "ro-t-k0-windows-extended.xml", "", "00020418"),
    ("lt-std", "Lithuanian (standard)", "Lietuvi\u0173", W + "lt-t-k0-windows-lt1582.xml", "", "00020427"),
    ("bs", "Bosnian (Latin)", "Bosanski, QWERTZ", W + "sl-t-k0-windows.xml", "bs", "0000141a"),
    ("bs-cyrl", "Bosnian (Cyrillic)", "\u0411\u043e\u0441\u0430\u043d\u0441\u043a\u0438", W + "bs-Cyrl-t-k0-windows.xml",
     "bs-Cyrl", "0000201a"),
    # Windows has no chart for Montenegrin: it uses the Serbian Latin one.
    ("me", "Montenegrin (Latin)", "Crnogorski, QWERTZ", W + "sr-Latn-t-k0-windows.xml", "sr-ME cnr", ""),
    ("bg-phonetic", "Bulgarian (phonetic)", "\u0411\u044a\u043b\u0433\u0430\u0440\u0441\u043a\u0438",
     W + "bg-t-k0-windows-qwerty.xml", "", "00040402"),
    ("ru-typewriter", "Russian (typewriter)", "\u0420\u0443\u0441\u0441\u043a\u0438\u0439", W + "ru-t-k0-windows-legacy.xml",
     "", "00010419"),
    ("ua-enhanced", "Ukrainian (enhanced)", "\u0423\u043a\u0440\u0430\u0457\u043d\u0441\u044c\u043a\u0430",
     W + "uk-t-k0-windows-extended.xml", "", "00020422"),
    ("uz", "Uzbek (Cyrillic)", "\u040e\u0437\u0431\u0435\u043a\u0447\u0430", W + "uz-t-k0-windows.xml", "uz", "00000843"),
    ("ky", "Kyrgyz", "\u041a\u044b\u0440\u0433\u044b\u0437\u0447\u0430", W + "ky-t-k0-windows.xml", "ky", "00000440"),
    ("mn", "Mongolian (Cyrillic)", "\u041c\u043e\u043d\u0433\u043e\u043b", W + "mn-t-k0-windows.xml", "mn", "00000450"),
    ("tg", "Tajik", "\u0422\u043e\u04b7\u0438\u043a\u04e3", W + "tg-t-k0-windows.xml", "tg", "00000428"),
    ("tt", "Tatar", "\u0422\u0430\u0442\u0430\u0440\u0447\u0430", W + "tt-t-k0-windows.xml", "tt", ""),
    ("ba", "Bashkir", "\u0411\u0430\u0448\u04a1\u043e\u0440\u0442", W + "ba-t-k0-windows.xml", "ba", ""),
    ("tk", "Turkmen", "T\u00fcrkmen\u00e7e", W + "tk-t-k0-windows.xml", "tk", "00000442"),
    ("az", "Azerbaijani (Latin)", "Az\u0259rbaycanca", W + "az-t-k0-windows.xml", "az", "0000042c"),
    ("az-cyrl", "Azerbaijani (Cyrillic)", "\u0410\u0437\u04d9\u0440\u0431\u0430\u0458\u04b9\u0430\u043d", W + "az-Cyrl-t-k0-windows.xml",
     "az-Cyrl", "0000082c"),
    ("ka-qwerty", "Georgian (QWERTY)", "\u10e5\u10d0\u10e0\u10d7\u10e3\u10da\u10d8", W + "ka-t-k0-windows-qwerty.xml", "",
     "00010437"),
    ("hy-west", "Armenian (Western)", "\u0540\u0561\u0575\u0565\u0580\u0567\u0576", W + "hy-AREVMDA-t-k0-windows.xml", "",
     "0001042b"),
    ("hy-phonetic", "Armenian (phonetic)", "\u0540\u0561\u0575\u0565\u0580\u0565\u0576", W + "hy-t-k0-windows-phonetic.xml",
     "", ""),
    ("he-std", "Hebrew (standard)", "\u05e2\u05d1\u05e8\u05d9\u05ea, SI 1452", W + "he-t-k0-windows-extended.xml", "",
     "0002040d"),
    ("ar-102", "Arabic (102)", "\u0627\u0644\u0639\u0631\u0628\u064a\u0629", W + "ar-t-k0-windows-102key.xml", "",
     "00010401"),
    ("fa-std", "Persian (standard)", "\u0641\u0627\u0631\u0633\u06cc, ISIRI 9147", W + "fa-t-k0-windows-extended.xml", "",
     "00050429"),
    ("ps", "Pashto", "\u067e\u069a\u062a\u0648", W + "ps-t-k0-windows.xml", "ps", "00000463"),
    ("ckb", "Central Kurdish", "\u06a9\u0648\u0631\u062f\u06cc\u06cc \u0646\u0627\u0648\u06d5\u0646\u062f\u06cc", W + "ckb-t-k0-windows.xml",
     "ckb ku", "00000492"),
    ("ug", "Uyghur", "\u0626\u06c7\u064a\u063a\u06c7\u0631\u0686\u06d5", W + "ug-t-k0-windows.xml", "ug", ""),
    ("dv", "Divehi (phonetic)", "\u078b\u07a8\u0788\u07ac\u0780\u07a8", W + "dv-t-k0-windows.xml", "dv", "00000465"),
    ("mr", "Marathi", "\u092e\u0930\u093e\u0920\u0940", W + "mr-t-k0-windows.xml", "mr", "0000044e"),
    ("ne", "Nepali", "\u0928\u0947\u092a\u093e\u0932\u0940", W + "ne-t-k0-windows.xml", "ne", "00000461"),
    ("gu", "Gujarati", "\u0a97\u0ac1\u0a9c\u0ab0\u0abe\u0aa4\u0ac0", W + "gu-t-k0-windows.xml", "gu", "00000447"),
    ("pa", "Punjabi (Gurmukhi)", "\u0a2a\u0a70\u0a1c\u0a3e\u0a2c\u0a40", W + "pa-t-k0-windows.xml", "pa", "00000446"),
    ("te", "Telugu", "\u0c24\u0c46\u0c32\u0c41\u0c17\u0c41", W + "te-t-k0-windows.xml", "te", "0000044a"),
    ("kn", "Kannada", "\u0c95\u0ca8\u0ccd\u0ca8\u0ca1", W + "kn-t-k0-windows.xml", "kn", "0000044b"),
    ("ml", "Malayalam", "\u0d2e\u0d32\u0d2f\u0d3e\u0d33\u0d02", W + "ml-t-k0-windows.xml", "ml", "0000044c"),
    ("or", "Odia", "\u0b13\u0b21\u0b3c\u0b3f\u0b06", W + "or-t-k0-windows.xml", "or", "00000448"),
    ("as", "Assamese (InScript)", "\u0985\u09b8\u09ae\u09c0\u09af\u09bc\u09be", W + "as-t-k0-windows.xml", "as", "0000044d"),
    ("si", "Sinhala", "\u0dc3\u0dd2\u0d82\u0dc4\u0dbd", W + "si-t-k0-windows-legacy.xml", "si", "0000045b"),
    ("km", "Khmer", "\u1781\u17d2\u1798\u17c2\u179a", W + "km-t-k0-windows.xml", "km", "00000453"),
    ("lo", "Lao", "\u0ea5\u0eb2\u0ea7", W + "lo-t-k0-windows.xml", "lo", "00000454"),
    ("my", "Burmese", "\u1019\u103c\u1014\u103a\u1019\u102c", W + "my-t-k0-windows.xml", "my", ""),
    ("bo", "Tibetan", "\u0f56\u0f7c\u0f51\u0f0b\u0f61\u0f72\u0f42", W + "bo-t-k0-windows.xml", "bo", "00000451"),
    ("th-patta", "Thai (Pattachote)", "\u0e44\u0e17\u0e22", W + "th-t-k0-windows-patta.xml", "", "0001041e"),
    ("ha", "Hausa", "Hausa", W + "ha-t-k0-windows.xml", "ha", "00000468"),
    ("yo", "Yoruba", "Yor\u00f9b\u00e1", W + "yo-t-k0-windows.xml", "yo", "0000046a"),
    ("ig", "Igbo", "Igbo", W + "ig-t-k0-windows.xml", "ig", "00000470"),
    ("wo", "Wolof", "Wolof", W + "wo-t-k0-windows.xml", "wo", "00000488"),
    ("mi", "Maori", "M\u0101ori", W + "mi-t-k0-windows.xml", "mi", "00000481"),
    ("haw", "Hawaiian", "\u02bb\u014clelo Hawai\u02bbi", W + "haw-t-k0-windows.xml", "haw", "00000475"),
    ("us-dvp", "English (US, Programmer Dvorak)", "Programmer Dvorak, dvp", "xkb:us:dvp", "", "", "physical=ansi"),
    ("us-norman", "English (US, Norman)", "Norman", "xkb:us:norman", "", "", "physical=ansi"),
    # Apple boards, from the CLDR macOS charts: the third level is Option, on either Option key.
    ("mac-us", "U.S. (Apple)", "macOS, QWERTY", "osx/en-t-k0-osx.xml", "", "", "apple=1", "physical=ansi"),
    ("mac-gb", "British (Apple)", "macOS, QWERTY", "osx/en-GB-t-k0-osx.xml", "", "", "apple=1", "physical=iso"),
    ("mac-dvorak", "Dvorak (Apple)", "macOS", "osx/en-t-k0-osx-dvorak.xml", "", "", "apple=1", "physical=ansi"),
    ("mac-colemak", "Colemak (Apple)", "macOS", "osx/en-t-k0-osx-colemak.xml", "", "", "apple=1", "physical=ansi"),
    ("mac-de", "German (Apple)", "macOS, Deutsch, QWERTZ", "osx/de-t-k0-osx.xml", "", "", "apple=1", "physical=iso"),
    ("mac-de-ch", "Swiss German (Apple)", "macOS, Schweiz", "osx/de-CH-t-k0-osx.xml", "", "", "apple=1", "physical=iso"),
    ("mac-fr", "French (Apple)", "macOS, Fran\u00e7ais, AZERTY", "osx/fr-t-k0-osx.xml", "", "", "apple=1", "physical=iso"),
    ("mac-fr-ch", "Swiss French (Apple)", "macOS, Suisse", "osx/fr-CH-t-k0-osx.xml", "", "", "apple=1", "physical=iso"),
    ("mac-es", "Spanish ISO (Apple)", "macOS, Espa\u00f1ol", "osx/es-t-k0-osx-extended.xml", "", "", "apple=1",
     "physical=iso"),
    ("mac-it", "Italian (Apple)", "macOS, Italiano", "osx/it-t-k0-osx.xml", "", "", "apple=1", "physical=iso"),
    ("mac-pt", "Portuguese (Apple)", "macOS, Portugu\u00eas", "osx/pt-PT-t-k0-osx.xml", "", "", "apple=1", "physical=iso"),
    ("mac-br", "Brazilian (Apple)", "macOS, Brasil", "osx/pt-t-k0-osx.xml", "", "", "apple=1", "physical=iso"),
    ("mac-nl", "Dutch (Apple)", "macOS, Nederlands", "osx/nl-t-k0-osx.xml", "", "", "apple=1", "physical=iso"),
    ("mac-da", "Danish (Apple)", "macOS, Dansk", "osx/da-t-k0-osx.xml", "", "", "apple=1", "physical=iso"),
    ("mac-no", "Norwegian (Apple)", "macOS, Norsk", "osx/nb-t-k0-osx.xml", "", "", "apple=1", "physical=iso"),
    ("mac-sv", "Swedish (Apple)", "macOS, Svenska", "osx/sv-t-k0-osx.xml", "", "", "apple=1", "physical=iso"),
    ("mac-fi", "Finnish (Apple)", "macOS, Suomi", "osx/fi-t-k0-osx.xml", "", "", "apple=1", "physical=iso"),
    ("mac-ru", "Russian (Apple)", "macOS, \u0420\u0443\u0441\u0441\u043a\u0438\u0439", "osx/ru-t-k0-osx.xml", "", "",
     "apple=1", "physical=iso"),
    ("mac-el", "Greek (Apple)", "macOS, \u0395\u03bb\u03bb\u03b7\u03bd\u03b9\u03ba\u03ac", "osx/el-t-k0-osx.xml", "", "",
     "apple=1", "physical=iso"),
    ("mac-tr", "Turkish Q (Apple)", "macOS, T\u00fcrk\u00e7e", "osx/tr-t-k0-osx-qwerty.xml", "", "", "apple=1",
     "physical=iso"),
    ("mac-he", "Hebrew (Apple)", "macOS, \u05e2\u05d1\u05e8\u05d9\u05ea", "osx/he-t-k0-osx.xml", "", "", "apple=1",
     "physical=ansi"),
    ("mac-ar", "Arabic (Apple)", "macOS, \u0627\u0644\u0639\u0631\u0628\u064a\u0629", "osx/ar-t-k0-osx.xml", "", "",
     "apple=1", "physical=ansi"),
    # CLDR has no macOS chart for these three: the JIS chart and the U.S. chart with input-method keys.
    ("mac-jp", "Japanese (Apple JIS)", "macOS, \u65e5\u672c\u8a9e, \u82f1\u6570 / \u304b\u306a", "chromeos/ja-t-k0-chromeos.xml",
     "", "", "apple=1", "physical=jis", "ime=ja"),
    ("mac-kr", "Korean (Apple)", "macOS, \ud55c\uad6d\uc5b4", "osx/en-t-k0-osx.xml", "", "", "apple=1", "physical=ansi",
     "ime=ko"),
    ("mac-zh", "Chinese (Apple, U.S. keys)", "macOS, \u4e2d\u6587, Pinyin", "osx/en-t-k0-osx.xml", "", "", "apple=1",
     "physical=ansi", "ime=zh"),
]

# The heading each layout is listed under in the picker. Every layout has to be in one.
GROUPS = {
    "English": "us us-intl gb gb-ext ie",
    "Western Europe": "de de-ch de-at fr fr-be fr-ch ca-fr ca-multi es es-latam pt pt-br pt-br-abnt it it-142 nl be "
                      "be-comma lb mt gd",
    "Northern Europe": "da no sv fi is fo se-no se-fi kl et lv lt lt-std",
    "Central and Eastern Europe": "pl pl-214 cs cs-qwerty cs-prog sk sk-qwerty hu hu-101 ro ro-prog hr sl bs sr-latn me sq",
    "Cyrillic": "ru ru-typewriter ua ua-enhanced by bg bg-phonetic sr bs-cyrl mk kk ky uz tg tt ba mn az-cyrl",
    "Greek, Turkish and the Caucasus": "gr tr tr-f az tk hy hy-west hy-phonetic ka ka-qwerty",
    "Middle East and Central Asia": "il he-std ar ar-102 fa fa-std ur ps ckb ug dv",
    "South Asia": "hi mr ne bn as gu pa or ta te kn ml si",
    "East and Southeast Asia": "jp kr zh zh-hant th th-patta vi km lo my bo",
    "Africa and the Pacific": "ha yo ig wo mi haw",
    "Alternative layouts": "us-dvorak us-dvorak-l us-dvorak-r us-dvp us-colemak us-colemak-dh us-workman us-norman fr-bepo",
    "Apple": "mac-us mac-gb mac-dvorak mac-colemak mac-de mac-de-ch mac-fr mac-fr-ch mac-es mac-it mac-pt mac-br "
             "mac-nl mac-da mac-no mac-sv mac-fi mac-ru mac-el mac-tr mac-he mac-ar mac-jp mac-kr mac-zh",
}
GROUP_OF = {key: group for group, keys in GROUPS.items() for key in keys.split()}

ROWS = {"E": range(0, 13), "D": range(1, 13), "C": range(1, 13), "B": range(1, 11)}
BASE_POSITIONS = [f"{row}{n:02d}" for row, numbers in ROWS.items() for n in numbers]
EXTRA = {"ansi": [], "iso": ["B00"], "abnt": ["B00", "B11"], "jis": ["E13", "B11"]}

# What a dead key shows, and the combining mark it stands for.
SPACING = {
    0x300: "`", 0x301: "\u00b4", 0x302: "^", 0x303: "~", 0x304: "\u00af", 0x306: "\u02d8", 0x307: "\u02d9",
    0x308: "\u00a8", 0x30A: "\u00b0", 0x30B: "\u02dd", 0x30C: "\u02c7", 0x327: "\u00b8", 0x328: "\u02db",
}
# The same table the device uses (input/DeadKeys.kt); a chart's combinations that differ from
# what it gives are written out as `x` lines.
COMBINING = {
    "`": "\u0300", "\u00b4": "\u0301", "'": "\u0301", "^": "\u0302", "\u02c6": "\u0302", "~": "\u0303",
    "\u02dc": "\u0303", "\u00af": "\u0304", "\u02d8": "\u0306", "\u02d9": "\u0307", "\u00a8": "\u0308",
    "\"": "\u0308", "\u02da": "\u030a", "\u00b0": "\u030a", "\u02dd": "\u030b", "\u02c7": "\u030c",
    "\u00b8": "\u0327", "\u02db": "\u0328", "\u0384": "\u0301", "\u0385": "\u0308\u0301",
}

KEYSYMS = {
    "grave": "`", "asciitilde": "~", "exclam": "!", "at": "@", "numbersign": "#", "dollar": "$",
    "percent": "%", "asciicircum": "^", "ampersand": "&", "asterisk": "*", "parenleft": "(",
    "parenright": ")", "minus": "-", "underscore": "_", "equal": "=", "plus": "+", "bracketleft": "[",
    "braceleft": "{", "bracketright": "]", "braceright": "}", "semicolon": ";", "colon": ":",
    "apostrophe": "'", "quotedbl": "\"", "backslash": "\\", "bar": "|", "comma": ",", "less": "<",
    "period": ".", "greater": ">", "slash": "/", "question": "?", "space": " ",
    "nobreakspace": "\u00a0", "exclamdown": "\u00a1", "onesuperior": "\u00b9", "masculine": "\u00ba",
    "twosuperior": "\u00b2", "ordfeminine": "\u00aa", "threesuperior": "\u00b3", "cent": "\u00a2",
    "sterling": "\u00a3", "EuroSign": "\u20ac", "yen": "\u00a5", "hstroke": "\u0127", "Hstroke": "\u0126",
    "eth": "\u00f0", "ETH": "\u00d0", "thorn": "\u00fe", "THORN": "\u00de",
    "leftsinglequotemark": "\u2018", "leftdoublequotemark": "\u201c", "rightsinglequotemark": "\u2019",
    "rightdoublequotemark": "\u201d", "endash": "\u2013", "emdash": "\u2014", "multiply": "\u00d7",
    "division": "\u00f7", "adiaeresis": "\u00e4", "Adiaeresis": "\u00c4", "aring": "\u00e5",
    "Aring": "\u00c5", "atilde": "\u00e3", "Atilde": "\u00c3", "oslash": "\u00f8", "Oslash": "\u00d8",
    "dstroke": "\u0111", "Dstroke": "\u0110", "lstroke": "\u0142", "Lstroke": "\u0141",
    "uacute": "\u00fa", "Uacute": "\u00da", "udiaeresis": "\u00fc", "Udiaeresis": "\u00dc",
    "odiaeresis": "\u00f6", "Odiaeresis": "\u00d6", "guillemotleft": "\u00ab", "guillemotright": "\u00bb",
    "aacute": "\u00e1", "Aacute": "\u00c1", "ssharp": "\u00df", "ntilde": "\u00f1", "Ntilde": "\u00d1",
    "eacute": "\u00e9", "Eacute": "\u00c9", "iacute": "\u00ed", "Iacute": "\u00cd", "oacute": "\u00f3",
    "Oacute": "\u00d3", "otilde": "\u00f5", "Otilde": "\u00d5", "ae": "\u00e6", "AE": "\u00c6",
    "ccedilla": "\u00e7", "Ccedilla": "\u00c7", "oe": "\u0153", "OE": "\u0152", "questiondown": "\u00bf",
    "paragraph": "\u00b6", "doublelowquotemark": "\u201e", "lessthanequal": "\u2264",
    "greaterthanequal": "\u2265", "plusminus": "\u00b1", "notsign": "\u00ac", "onequarter": "\u00bc",
    "onehalf": "\u00bd", "threequarters": "\u00be", "degree": "\u00b0", "notequal": "\u2260",
    "minutes": "\u2032", "seconds": "\u2033", "permille": "\u2030", "brokenbar": "\u00a6",
    "section": "\u00a7", "egrave": "\u00e8", "Egrave": "\u00c8", "schwa": "\u0259", "SCHWA": "\u018f",
    "ugrave": "\u00f9", "Ugrave": "\u00d9", "copyright": "\u00a9", "registered": "\u00ae",
    "trademark": "\u2122", "ecircumflex": "\u00ea", "Ecircumflex": "\u00ca", "agrave": "\u00e0",
    "Agrave": "\u00c0", "ellipsis": "\u2026", "periodcentered": "\u00b7", "dagger": "\u2020",
    "doubledagger": "\u2021", "currency": "\u00a4", "cedilla": "\u00b8", "diaeresis": "\u00a8",
    "acute": "\u00b4", "macron": "\u00af", "mu": "\u00b5", "idiaeresis": "\u00ef", "Idiaeresis": "\u00cf",
    "ediaeresis": "\u00eb", "Ediaeresis": "\u00cb", "ocircumflex": "\u00f4", "Ocircumflex": "\u00d4",
    "icircumflex": "\u00ee", "Icircumflex": "\u00ce", "acircumflex": "\u00e2", "Acircumflex": "\u00c2",
    "ucircumflex": "\u00fb", "Ucircumflex": "\u00db", "yacute": "\u00fd", "Yacute": "\u00dd",
    "igrave": "\u00ec", "Igrave": "\u00cc", "ograve": "\u00f2", "Ograve": "\u00d2",
    "hyphen": "\u00ad", "endash": "\u2013", "emdash": "\u2014", "onehalf": "\u00bd", "cent": "\u00a2",
    "yen": "\u00a5", "sterling": "\u00a3", "exclamdown": "\u00a1", "questiondown": "\u00bf",
    "paragraph": "\u00b6", "section": "\u00a7", "registered": "\u00ae", "trademark": "\u2122",
    "guillemotleft": "\u00ab", "guillemotright": "\u00bb", "udiaeresis": "\u00fc", "Udiaeresis": "\u00dc",
    "ccedilla": "\u00e7", "Ccedilla": "\u00c7", "aring": "\u00e5", "Aring": "\u00c5", "oslash": "\u00f8",
    "Oslash": "\u00d8", "ae": "\u00e6", "AE": "\u00c6", "eacute": "\u00e9", "Eacute": "\u00c9",
    "eth": "\u00f0", "ETH": "\u00d0", "thorn": "\u00fe", "THORN": "\u00de", "ntilde": "\u00f1",
    "Ntilde": "\u00d1", "ssharp": "\u00df", "EuroSign": "\u20ac",
}
# Dead keysyms: the spacing form where Windows charts use one, else the combining mark itself.
DEAD_KEYSYMS = {
    "dead_grave": "`", "dead_acute": "\u00b4", "dead_circumflex": "^", "dead_tilde": "~",
    "dead_macron": "\u00af", "dead_breve": "\u02d8", "dead_abovedot": "\u02d9", "dead_diaeresis": "\u00a8",
    "dead_abovering": "\u00b0", "dead_doubleacute": "\u02dd", "dead_caron": "\u02c7", "dead_cedilla": "\u00b8",
    "dead_ogonek": "\u02db", "dead_stroke": "\u0338", "dead_horn": "\u031b", "dead_belowcomma": "\u0326",
    "dead_hook": "\u0309", "dead_belowdot": "\u0323", "dead_currency": "\u00a4", "dead_greek": "\u00b5",
}
XKB_POSITIONS = {"TLDE": "E00", "BKSL": "C12", "LSGT": "B00"}
for _row, _prefix in (("E", "AE"), ("D", "AD"), ("C", "AC"), ("B", "AB")):
    for _n in range(1, 13):
        XKB_POSITIONS[f"{_prefix}{_n:02d}"] = f"{_row}{_n:02d}"


def unescape(text):
    """CLDR writes `\\u{22}` (one or more code points) for characters XML makes awkward."""
    return re.sub(r"\\u\{([0-9A-Fa-f ]+)\}",
                  lambda m: "".join(chr(int(part, 16)) for part in m.group(1).split()), text)


def alternative_matches(alternative, wanted):
    required = set()
    allowed = set()
    for part in alternative.split("+"):
        name = part.rstrip("?")
        allowed.add(name)
        if not part.endswith("?"):
            required.add(name)
    return required <= wanted <= allowed


def level_of(modifiers, wanted):
    return any(alternative_matches(alternative, wanted) for alternative in modifiers.split())


def levels_for(root):
    """The four levels of a chart: the third is AltGr on PC charts and Option on macOS charts."""
    names = " ".join(key_map.get("modifiers") or "" for key_map in root.findall("keyMap"))
    third = "altR" if "altR" in names else "opt"
    return [set(), {"shift"}, {third}, {third, "shift"}]


def rule(dead, base):
    """What the device makes of a dead key followed by [base] without any `x` line."""
    if base == " " or base == dead:
        return dead
    mark = COMBINING.get(dead) or (dead if unicodedata.combining(dead[0]) else None)
    if mark:
        composed = unicodedata.normalize("NFC", base + mark)
        if len(composed) == 1:
            return composed
    return dead + base


def read_cldr(path):
    """({position: [4 legends]}, {position: dead bits}, [(from, to)]) from one CLDR chart."""
    root = ET.parse(path).getroot()
    transforms = []
    for block in root.findall("transforms"):
        for item in block.findall("transform"):
            transforms.append((unescape(item.get("from")), unescape(item.get("to"))))
    prefixes = {source[0] for source, _ in transforms if len(source) >= 2}
    legends = {}
    dead = {}
    for key_map in root.findall("keyMap"):
        modifiers = key_map.get("modifiers") or ""
        for level, wanted in enumerate(levels_for(root)):
            matches = (modifiers == "" and not wanted) or (modifiers != "" and level_of(modifiers, wanted))
            if not matches:
                continue
            for item in key_map.findall("map"):
                position = item.get("iso")
                # Chrome OS charts call the 0x2B key D13 on ANSI boards; here it is always C12.
                if position == "D13":
                    position = "C12"
                text = unescape(item.get("to") or "")
                slot = legends.setdefault(position, ["", "", "", ""])
                if slot[level]:
                    continue
                is_dead = len(text) == 1 and text in prefixes and item.get("transform") != "no"
                if is_dead and ord(text) in SPACING:
                    text = SPACING[ord(text)]
                slot[level] = text
                if is_dead:
                    dead[position] = dead.get(position, 0) | (1 << level)
    spoken = []
    for source, target in transforms:
        if len(source) == 2:
            first = SPACING.get(ord(source[0]), source[0])
            spoken.append((first + source[1], target))
    return legends, dead, spoken


def keysym(name):
    """(text, is dead) for an XKB keysym name."""
    if name in DEAD_KEYSYMS:
        return DEAD_KEYSYMS[name], True
    if name in KEYSYMS:
        return KEYSYMS[name], False
    if len(name) == 1:
        return name, False
    match = re.fullmatch(r"U([0-9A-Fa-f]{4,6})", name)
    if match:
        return chr(int(match.group(1), 16)), False
    match = re.fullmatch(r"0x100([0-9A-Fa-f]{4})", name)
    if match:
        return chr(int(match.group(1), 16)), False
    sys.exit(f"Unknown XKB keysym '{name}': add it to KEYSYMS.")


def read_xkb(folder, file_name, section, seen=()):
    """The same triple as read_cldr for one `xkb_symbols` section, following its includes."""
    text = open(os.path.join(folder, file_name), encoding="utf-8").read()
    if section is None:
        match = re.search(r'default[^\n]*\n\s*xkb_symbols\s+"([^"]+)"', text)
        section = match.group(1)
    match = re.search(r'xkb_symbols\s+"' + re.escape(section) + r'"\s*\{(.*?)\n\};', text, re.S)
    if not match:
        sys.exit(f"No section {section} in XKB file {file_name}.")
    body = re.sub(r"//[^\n]*", "", match.group(1))
    legends = {}
    dead = {}
    # Includes first, in order; the section's own keys override them.
    for include in re.findall(r'include\s+"([^"]+)"', body):
        inner = re.fullmatch(r"(\w+)(?:\(([^)]+)\))?", include)
        if not inner or inner.group(1) not in ("us", "fr"):
            continue  # level3(...), keypad(...): switches and the number pad, not legends
        if (inner.group(1), inner.group(2)) in seen:
            continue
        more, more_dead, _ = read_xkb(folder, inner.group(1), inner.group(2), seen + ((file_name, section),))
        legends.update(more)
        dead.update(more_dead)
    for name, statement in re.findall(r"key\s*<(\w+)>\s*\{(.*?)\}\s*;", body, re.S):
        position = XKB_POSITIONS.get(name)
        groups = re.findall(r"\[([^\[\]]*)\]", statement)
        if position is None or not groups:
            continue
        # The symbols are the longest bracket group; `type[group1] = ...` may stand beside it.
        symbols = max(groups, key=len)
        slot = ["", "", "", ""]
        bits = 0
        for level, symbol in enumerate(part.strip() for part in symbols.split(",")):
            if level >= 4 or not symbol:
                continue
            slot[level], is_dead = keysym(symbol)
            if is_dead:
                bits |= 1 << level
        legends[position] = slot
        dead.pop(position, None)
        if bits:
            dead[position] = bits
    return legends, dead, []


def shown(text):
    """Escapes what would not survive a tab-separated line or would not show in an editor."""
    out = []
    for char in text:
        category = unicodedata.category(char)
        if char == "\\" or category[0] in "CM" or category in ("Zs", "Zl", "Zp"):
            out.append("\\u{%X}" % ord(char))
        else:
            out.append(char)
    return "".join(out)


def clean(legends, dead):
    """Drops control characters and third-level legends that only repeat the first two."""
    for position, slot in legends.items():
        for level in range(4):
            if any(ord(char) < 0x20 or ord(char) == 0x7F for char in slot[level]):
                slot[level] = ""
        bits = dead.get(position, 0)
        for level in (2, 3):
            if slot[level] and slot[level] == slot[level - 2] and ((bits >> level) & 1) == ((bits >> (level - 2)) & 1):
                slot[level] = ""
        for level in range(4):
            if not slot[level]:
                bits &= ~(1 << level)
        dead[position] = bits


def physical_of(legends, options):
    if "physical" in options:
        return options["physical"]
    # Windows charts fill the extra ISO key on every layout; on an ANSI layout it only repeats
    # the 0x2B key, on an ISO layout it has legends of its own.
    return "iso" if legends.get("B00") and legends.get("B00") != legends.get("C12") else "ansi"


BLANK_LIMIT = 4


def build(layout, cldr, xkb):
    key, name, detail, source, locales, klids = layout[:6]
    options = dict(option.split("=", 1) for option in layout[6:])
    if source.startswith("xkb:"):
        _, file_name, section = source.split(":")
        legends, dead, spoken = read_xkb(xkb, file_name, section)
        credit = f"xkeyboard-config symbols/{file_name}({section})"
    else:
        legends, dead, spoken = read_cldr(os.path.join(cldr, "keyboards", *source.split("/")))
        credit = "CLDR 43 keyboards/" + source
    clean(legends, dead)
    physical = physical_of(legends, options)
    positions = [p for p in BASE_POSITIONS if not (physical == "jis" and p == "E00")] + EXTRA[physical]
    # A few Indic charts leave a key without output; it stays on the board as a blank key.
    blank = [p for p in positions if not legends.get(p, ["", ""])[0]]
    if len(blank) > BLANK_LIMIT:
        sys.exit(f"{key}: the source has no legend for {' '.join(blank)}.")
    for position in blank:
        legends.setdefault(position, ["", "", "", ""])
    used = {slot[level] for p in positions for level, slot in ((l, legends[p]) for l in range(4))
            if (dead.get(p, 0) >> level) & 1}
    flags = []
    if any(legends[p][2] or legends[p][3] for p in positions):
        flags.append("altgr")
    if "ime" in options:
        flags.append("ime-" + options["ime"])
    if "apple" in options:
        flags.append("apple")
    # The short code on the keyboard's language key: the language of the source chart.
    code = source.split(":")[1] if source.startswith("xkb:") else source.split("/")[1].split("-")[0]
    code = {"us": "en"}.get(code, code).upper()
    lines = ["\t".join(["@", key, physical, ",".join(flags), name, detail, options.get("keywords", ""),
                        ",".join(locales.split()), ",".join(klids.split()), credit, code, GROUP_OF[key]])]
    for position in positions:
        slot = legends[position]
        lines.append("\t".join(["k", position] + [shown(text) for text in slot] + ["%X" % dead.get(position, 0)]))
    exceptions = 0
    for pair, target in sorted(set(spoken)):
        if pair[0] in used and target and rule(pair[0], pair[1]) != target:
            lines.append("\t".join(["x", shown(pair), shown(target)]))
            exceptions += 1
    return lines, physical, flags, exceptions, blank


def write(path, text):
    os.makedirs(os.path.dirname(path), exist_ok=True)
    with open(path, "w", encoding="utf-8", newline="\n") as out:
        out.write(text)


def main():
    parser = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    parser.add_argument("--cldr", required=True, help="folder holding keyboards/ and LICENSE.txt of CLDR 43")
    parser.add_argument("--xkb", required=True, help="folder holding xkeyboard-config's us, fr and COPYING")
    args = parser.parse_args()

    ids = [layout[0] for layout in LAYOUTS]
    if set(ids) != set(GROUP_OF):
        sys.exit(f"Layouts and GROUPS differ: {sorted(set(ids) ^ set(GROUP_OF))}")
    if len(ids) != len(set(ids)):
        sys.exit("Duplicate layout id.")
    for field, label in ((4, "locale"), (5, "KLID")):
        seen = {}
        for layout in LAYOUTS:
            for value in layout[field].split():
                if value in seen:
                    sys.exit(f"{label} {value} is claimed by {seen[value]} and {layout[0]}.")
                seen[value] = layout[0]

    out = [
        "# UberDisplay keyboard layouts, format 2. Generated by android/tools/gen_keyboard_layouts.py; do not edit.",
        "# Legends from Unicode CLDR 43 keyboard charts (Unicode licence) and, for Colemak, Colemak-DH,",
        "# Workman, Norman, Programmer Dvorak and BEPO, from xkeyboard-config (MIT/X11-style licences).",
        "# See assets/licenses/.",
        "\t".join(["g"] + list(GROUPS)),
    ]
    for layout in LAYOUTS:
        lines, physical, flags, exceptions, blank = build(layout, args.cldr, args.xkb)
        out.extend(lines)
        note = f"  blank: {' '.join(blank)}" if blank else ""
        print(f"{layout[0]:14} {physical:5} {','.join(flags):12} {exceptions:3} dead-key exceptions  {layout[1]}{note}")
    write(os.path.join(ASSETS, "keyboard", "layouts.txt"), "\n".join(out) + "\n")

    licence = open(os.path.join(args.cldr, "LICENSE.txt"), encoding="utf-8-sig").read()
    write(os.path.join(ASSETS, "licenses", "Unicode-CLDR.txt"), licence.replace("\r\n", "\n"))
    copying = open(os.path.join(args.xkb, "COPYING"), encoding="utf-8").read()
    write(os.path.join(ASSETS, "licenses", "xkeyboard-config.txt"), copying.replace("\r\n", "\n"))
    size = os.path.getsize(os.path.join(ASSETS, "keyboard", "layouts.txt"))
    print(f"{len(LAYOUTS)} layouts, {size} bytes")


if __name__ == "__main__":
    main()
