package com.supermarsx.uberdisplay.input

import android.content.Context
import com.supermarsx.uberdisplay.settings.SettingsSearch

/** The physical board a layout is printed on. */
enum class KeyboardPhysical {
    /** US style: wide Enter, no key between the left Shift and Z. */
    ANSI,

    /** Tall Enter and one extra key next to the left Shift. */
    ISO,

    /** Japanese: tall Enter, extra keys for yen and ro, and the conversion keys beside Space. */
    JIS,

    /** Brazilian: an ISO board with one more key next to the right Shift. */
    ABNT
}

/**
 * What one key shows and types at each level: 0 plain, 1 Shift, 2 AltGr, 3 Shift+AltGr.
 * An empty text means the level types nothing. Bit n of [dead] marks level n as a dead key.
 */
class KeyLegends(val levels: List<String>, val dead: Int = 0) {
    fun level(shift: Boolean, altGr: Boolean): Int = (if (shift) 1 else 0) + (if (altGr) 2 else 0)

    fun text(level: Int): String = levels.getOrElse(level) { "" }

    fun isDead(level: Int): Boolean = (dead shr level) and 1 != 0

    /** The level the keycap shows: the AltGr level when it has a legend, else the one below it. */
    fun shownLevel(shift: Boolean, altGr: Boolean): Int {
        val wanted = level(shift, altGr)
        return if (wanted >= 2 && text(wanted).isEmpty()) wanted - 2 else wanted
    }

    /** The main legend of the keycap at the current modifiers; the Space key shows none. */
    fun keycap(shift: Boolean, altGr: Boolean): String =
        if (text(0) == " ") "" else display(text(shownLevel(shift, altGr)))

    /** True when Shift only turns the letter into its capital, as on a letter key. */
    val isLetterPair: Boolean
        get() = text(0).isNotEmpty() && text(1) != text(0) && text(1) == text(0).uppercase()

    companion object {
        /** How a legend is drawn: marks get a dotted circle to sit on, invisible ones a name. */
        fun display(text: String): String {
            if (text.isEmpty()) return text
            NAMES[text]?.let { return it }
            val first = text.codePointAt(0)
            return when (Character.getType(first).toByte()) {
                Character.NON_SPACING_MARK, Character.COMBINING_SPACING_MARK, Character.ENCLOSING_MARK ->
                    "\u25CC" + text
                else -> text
            }
        }

        private val NAMES = mapOf(
            " " to "\u2423", "\u00A0" to "NBSP", "\u202F" to "NNBSP", "\u00AD" to "SHY",
            "\u200C" to "ZWNJ", "\u200D" to "ZWJ", "\u200E" to "LRM", "\u200F" to "RLM"
        )
    }
}

/** One keyboard language: its board and the legends of every key by position. */
class KeyboardLocale(
    val id: String,
    val physical: KeyboardPhysical,
    val flags: Set<String>,
    val name: String,
    /** Native name and layout family, shown under the name and searched. */
    val detail: String,
    val keywords: String,
    /** Device languages this layout is the usual one for, as `lang`, `lang-REGION` or `lang-Script`. */
    val locales: List<String>,
    /** Windows layout ids (KLID, eight hex digits, lower case) this layout answers to. */
    val klids: List<String>,
    val source: String,
    /** Legends by ISO 9995 position: `E00`..`E13`, `D01`..`D12`, `C01`..`C12`, `B00`..`B11`. */
    val keys: Map<String, KeyLegends>,
    /** Dead-key combinations that differ from Unicode composition: dead + next -> result. */
    val deadExceptions: Map<String, String>,
    /** The short code shown on the keyboard's language key, such as `DE`. */
    val code: String = id.take(2).uppercase(),
    /** The heading the picker lists the layout under. */
    val group: String = ""
) {
    /** True when the right Alt key selects a third level; otherwise it is a plain Alt. */
    val hasAltGr: Boolean get() = "altgr" in flags

    /** A macOS layout: the third level is on either Option key, and the board is Apple's. */
    val apple: Boolean get() = "apple" in flags

    /** `ja`, `ko` or `zh` when the language is typed through an input method on the PC. */
    val ime: String? get() = flags.firstOrNull { it.startsWith("ime-") }?.removePrefix("ime-")

    val physicalName: String get() = physical.name

    /** The positions a board of this kind has, in file order. */
    fun expectedPositions(): List<String> = positionsOf(physical)

    companion object {
        fun positionsOf(physical: KeyboardPhysical): List<String> {
            val out = ArrayList<String>()
            for (n in 0..12) if (!(physical == KeyboardPhysical.JIS && n == 0)) out.add(position('E', n))
            for (n in 1..12) out.add(position('D', n))
            for (n in 1..12) out.add(position('C', n))
            for (n in 1..10) out.add(position('B', n))
            when (physical) {
                KeyboardPhysical.ANSI -> Unit
                KeyboardPhysical.ISO -> out.add("B00")
                KeyboardPhysical.ABNT -> out.addAll(listOf("B00", "B11"))
                KeyboardPhysical.JIS -> out.addAll(listOf("E13", "B11"))
            }
            return out
        }

        private fun position(row: Char, n: Int) = row + n.toString().padStart(2, '0')
    }
}

/** Every layout the app ships, with lookup by id, device language, Windows layout id and search. */
class KeyboardLocaleSet(val layouts: List<KeyboardLocale>, groupOrder: List<String> = emptyList()) {
    /** The picker's headings in order; a heading the file does not list comes last. */
    val groups: List<String> = (groupOrder + layouts.map { it.group }).filter { it.isNotEmpty() }.distinct()

    /** The layouts under each heading, by name. */
    fun grouped(): List<Pair<String, List<KeyboardLocale>>> =
        groups.map { group -> group to sorted.filter { it.group == group } }.filter { it.second.isNotEmpty() } +
            sorted.filter { it.group.isEmpty() }.let { if (it.isEmpty()) emptyList() else listOf("" to it) }

    private val byId = layouts.associateBy { it.id }
    private val byLocale = HashMap<String, KeyboardLocale>().apply {
        for (layout in layouts) for (tag in layout.locales) put(tag.lowercase(), layout)
    }
    private val byKlid = HashMap<String, KeyboardLocale>().apply {
        for (layout in layouts) for (klid in layout.klids) put(klid.lowercase(), layout)
    }

    /** The layouts in the order they are listed: by name. */
    val sorted: List<KeyboardLocale> = layouts.sortedBy { SettingsSearch.fold(it.name) }

    fun byId(id: String?): KeyboardLocale? = byId[id]

    /**
     * The usual layout for a device language. The region wins over the script, the script over
     * the bare language: `de-CH` is Swiss German, `sr-Latn` Serbian Latin, `pt` Brazilian.
     */
    fun forLocale(language: String, country: String = "", script: String = ""): KeyboardLocale? {
        val lang = language.lowercase()
        if (lang.isEmpty()) return null
        if (country.isNotEmpty()) byLocale["$lang-${country.lowercase()}"]?.let { return it }
        if (script.isNotEmpty()) byLocale["$lang-${script.lowercase()}"]?.let { return it }
        return byLocale[lang]
    }

    /** The layout for a Windows layout id such as `00000407`; null when it is not one we know. */
    fun forKlid(klid: String?): KeyboardLocale? {
        val clean = klid?.trim()?.lowercase().orEmpty()
        if (clean.isEmpty()) return null
        return byKlid[clean.padStart(8, '0')]
    }

    /**
     * Layouts matching every word of [query], best first. Words are matched without case or
     * accents against the name, the native name, the layout family, the board and the
     * language codes. An empty query lists everything by name.
     */
    fun search(query: String): List<KeyboardLocale> {
        val words = SettingsSearch.tokens(query)
        if (words.isEmpty()) return sorted
        val scored = ArrayList<Pair<Int, KeyboardLocale>>()
        for (layout in sorted) {
            val name = SettingsSearch.fold(layout.name)
            val rest = SettingsSearch.fold(
                listOf(
                    layout.detail, layout.keywords, layout.physicalName, layout.id, layout.code, layout.group,
                    layout.locales.joinToString(" ")
                )
                    .joinToString(" ")
            )
            var total = 0
            var matched = true
            for (word in words) {
                val score = when {
                    name.startsWith(word) -> 0
                    startsWord(name, word) -> 1
                    name.contains(word) -> 2
                    startsWord(rest, word) -> 3
                    rest.contains(word) -> 4
                    else -> -1
                }
                if (score < 0) {
                    matched = false
                    break
                }
                total += score
            }
            if (matched) scored.add(total to layout)
        }
        return scored.sortedBy { it.first }.map { it.second }
    }

    private fun startsWord(text: String, word: String): Boolean {
        var at = text.indexOf(word)
        while (at >= 0) {
            if (at == 0 || !text[at - 1].isLetterOrDigit()) return true
            at = text.indexOf(word, at + 1)
        }
        return false
    }

    /** Where the layout in use came from. */
    enum class Origin { CHOSEN, PC, DEVICE_LANGUAGE, DEFAULT }

    class Resolved(val layout: KeyboardLocale, val origin: Origin)

    /**
     * The layout for a stored setting. A stored id is used as it is. "Match the PC" ([AUTO],
     * also an unknown id) takes the layout the PC reported ([hostKlid]) when it is one we
     * know, else the usual layout of the device language, else US.
     */
    fun resolve(
        setting: String?,
        hostKlid: String?,
        language: String,
        country: String = "",
        script: String = ""
    ): Resolved {
        byId[setting]?.let { return Resolved(it, Origin.CHOSEN) }
        forKlid(hostKlid)?.let { return Resolved(it, Origin.PC) }
        forLocale(language, country, script)?.let { return Resolved(it, Origin.DEVICE_LANGUAGE) }
        return Resolved(byId[DEFAULT_ID] ?: layouts.first(), Origin.DEFAULT)
    }

    companion object {
        const val AUTO = "auto"
        const val DEFAULT_ID = "us"

        /** Reads the generated asset; see `android/tools/gen_keyboard_layouts.py` for the format. */
        fun parse(text: String): KeyboardLocaleSet {
            val layouts = ArrayList<KeyboardLocale>()
            var head: List<String>? = null
            var keys = LinkedHashMap<String, KeyLegends>()
            var exceptions = LinkedHashMap<String, String>()
            var groups: List<String> = emptyList()

            fun finish() {
                val h = head ?: return
                layouts.add(
                    KeyboardLocale(
                        id = h[1],
                        physical = KeyboardPhysical.valueOf(h[2].uppercase()),
                        flags = h[3].split(',').filter { it.isNotEmpty() }.toSet(),
                        name = h[4],
                        detail = h[5],
                        keywords = h[6],
                        locales = h[7].split(',').filter { it.isNotEmpty() },
                        klids = h[8].split(',').filter { it.isNotEmpty() },
                        source = h[9],
                        keys = keys,
                        deadExceptions = exceptions,
                        code = h.getOrNull(10)?.takeIf { it.isNotEmpty() } ?: h[1].take(2).uppercase(),
                        group = h.getOrNull(11).orEmpty()
                    )
                )
                keys = LinkedHashMap()
                exceptions = LinkedHashMap()
            }

            for (line in text.lineSequence()) {
                if (line.isEmpty() || line.startsWith("#")) continue
                val fields = line.split('\t')
                when (fields[0]) {
                    "@" -> {
                        finish()
                        require(fields.size >= 10) { "Short layout header: $line" }
                        head = fields
                    }
                    "k" -> {
                        require(fields.size >= 7) { "Short key line: $line" }
                        require(fields[1] !in keys) { "Position ${fields[1]} twice in ${head?.get(1)}" }
                        keys[fields[1]] = KeyLegends(
                            (2..5).map { unescape(fields[it]) },
                            fields[6].toInt(16)
                        )
                    }
                    "x" -> if (fields.size >= 3) exceptions[unescape(fields[1])] = unescape(fields[2])
                    "g" -> groups = fields.drop(1)
                }
            }
            finish()
            return KeyboardLocaleSet(layouts, groups)
        }

        private val ESCAPE = Regex("""\\u\{([0-9A-Fa-f]+)\}""")

        fun unescape(text: String): String =
            if ('\\' !in text) text
            else ESCAPE.replace(text) { String(Character.toChars(it.groupValues[1].toInt(16))) }

        const val ASSET = "keyboard/layouts.txt"

        @Volatile
        private var loaded: KeyboardLocaleSet? = null

        /** The shipped layouts, read once. An unreadable asset leaves an empty set (US labels). */
        fun get(context: Context): KeyboardLocaleSet {
            loaded?.let { return it }
            synchronized(this) {
                loaded?.let { return it }
                val set = try {
                    parse(context.applicationContext.assets.open(ASSET).bufferedReader(Charsets.UTF_8).use { it.readText() })
                } catch (e: Exception) {
                    android.util.Log.e("KeyboardLocales", "layouts unreadable", e)
                    KeyboardLocaleSet(emptyList())
                }
                loaded = set
                return set
            }
        }

        /** The layout in effect for the stored settings, the PC's report and the device language. */
        fun current(
            context: Context,
            prefs: android.content.SharedPreferences,
            mode: String = KeyboardSwitcher.MODE_KEYBOARD
        ): Resolved? {
            val set = get(context)
            if (set.layouts.isEmpty()) return null
            val locale = context.resources.configuration.locales[0]
            return set.resolve(
                KeyboardSwitcher.stored(prefs, mode), HostKeyboardLayout.klid,
                locale.language, locale.country, locale.script
            )
        }

        const val PREF = "kbd_locale"
        const val PREF_TYPE_CHARS = "kbd_type_chars"
    }
}

/**
 * The Windows layout id the connected PC reported in `HostInfo` (spec.md, `HostInfo`), or null.
 * No host sends it yet, so "Match the PC" falls through to the device language until one does.
 */
object HostKeyboardLayout {
    @Volatile
    var klid: String? = null

    /**
     * What the connected PC runs, from the optional `os` byte of `HostInfo`: 0 not reported,
     * 1 Windows, 2 macOS, 3 Linux. No host sends it yet.
     */
    @Volatile
    var os: Int = 0
}
