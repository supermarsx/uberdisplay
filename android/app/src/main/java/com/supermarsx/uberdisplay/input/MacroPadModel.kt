package com.supermarsx.uberdisplay.input

import com.supermarsx.uberdisplay.help.HelpJson

/*
 * The macro pad as data, and its JSON. Nothing here uses Android types (the JSON reader is
 * the app's own small one), so all of it is unit-tested on the JVM.
 *
 * Stored format (preference `macro_deck`, the `macros` of a settings file and of the synced
 * profile, and a pad file): a JSON array of buttons.
 *
 *   [ { "label": "Copy", "keys": "Ctrl+C", "color": "accent" }, ... ]
 *
 * Every button is an object. The first three fields are the original (version 1) format and
 * are always written; the others are version 2 and are written only when they are not at
 * their default, so a pad that uses none of them is byte-for-byte a version 1 pad.
 *
 *   label       string, ""        the text on the tile
 *   keys        string, ""        a shortcut or a sequence in the Macro syntax
 *   color       string, "plain"   one of MacroPadFormat.COLORS; anything else is drawn plain
 *   icon        string, ""        one of MacroIcons.NAMES; anything else is drawn as a diamond
 *   page        string, ""        the page the button is on; pages are in order of first use
 *   group       string, ""        a heading shown above the first button of each run of a group
 *   w, h        whole number, 1   cells the tile spans, 1..8
 *   text        string, ""        text to type
 *   local       string, ""        something the device does itself (MacroLocal)
 *   hostAction  string, ""        the id of a button defined on the PC
 *   repeat      boolean, false    repeat while the tile is held
 *   sub         string, ""        a second line saying what the tile does ("PowerShell script")
 *   badge       string, ""        the small mark in the corner: one of MacroPadFormat.BADGES;
 *                                 empty picks it from what the button does
 *   managed     boolean, false    defined on the PC: read-only on the device
 *
 * Fields the PC adds to its buttons, kept as they came and read but never set by the device:
 *   repeatMs    number            repeat this often while held (20 to 60000)
 *   altLabel, altIcon, altColor   strings: what a toggle shows in its second state
 *   devices     array of strings  device ids the button is for; absent means every device
 *   columns     number            the grid the pad was designed on (not used by the device)
 *
 * What a button does is the first of hostAction, local, text, keys that is not empty. A
 * button with a hostAction is always managed. Fields this app does not know are kept and
 * written back unchanged; a known field with a value of the wrong type counts as absent.
 *
 * Also read (never written by the device): an object `{ "version": 2, "pages": [...],
 * "buttons": [...] }`. `pages` gives the order of the pages, as names or as
 * `{ "id": .., "title": .. }`; a button's `page` may then be an id, a title or an index.
 * The buttons are put in that page order and the wrapper is dropped.
 */

/** What a press of a button does. */
enum class MacroKind { KEYS, TEXT, LOCAL, HOST }

/** One button on the macro pad. [keys] uses the [Macro] shortcut syntax. */
data class MacroButton(
    val label: String,
    val keys: String,
    val color: String = "plain",
    val icon: String = "",
    val page: String = "",
    val group: String = "",
    val w: Int = 1,
    val h: Int = 1,
    val text: String = "",
    val local: String = "",
    val hostAction: String = "",
    val repeat: Boolean = false,
    val managed: Boolean = false,
    val sub: String = "",
    val badge: String = "",
    /** Fields of the stored button this app does not know, written back as they came. */
    val extras: Map<String, Any?> = emptyMap()
) {
    val kind: MacroKind
        get() = when {
            hostAction.isNotEmpty() -> MacroKind.HOST
            local.isNotEmpty() -> MacroKind.LOCAL
            text.isNotEmpty() -> MacroKind.TEXT
            else -> MacroKind.KEYS
        }

    /** Defined on the PC: shown and pressed here, edited there. */
    val isManaged: Boolean get() = managed || hostAction.isNotEmpty()

    /** The corner mark: the stored one when this app knows it, else by what the button does. */
    val badgeKind: String
        get() = if (badge in MacroPadFormat.BADGES) badge else when (kind) {
            MacroKind.HOST -> "pc"
            MacroKind.TEXT -> "text"
            MacroKind.LOCAL -> "device"
            MacroKind.KEYS -> "key"
        }

    // What the PC adds to its buttons. This app keeps these fields as they came (they are in
    // [extras]) and reads them here.

    /** `repeatMs`: the PC asks for a repeat this often while the button is held; 0 when absent. */
    val repeatMs: Long
        get() = (extras["repeatMs"] as? Double)?.takeIf { it >= 1.0 }?.coerceIn(20.0, 60_000.0)?.toLong() ?: 0L

    /** `altLabel`, `altIcon`, `altColor`: what a toggle shows in its second state. */
    val altLabel: String get() = extras["altLabel"] as? String ?: ""
    val altIcon: String get() = extras["altIcon"] as? String ?: ""
    val altColor: String get() = extras["altColor"] as? String ?: ""

    /**
     * `devices`: the device ids (32 hex digits) the button is meant for. A button without the
     * list is for every device; so is every button while this device's id is not known.
     */
    fun shownOn(deviceId: String): Boolean {
        val only = extras["devices"] as? List<*> ?: return true
        if (deviceId.isEmpty()) return true
        return only.any { (it as? String).equals(deviceId, ignoreCase = true) }
    }
}

/** The things a button can make the device itself do (`local`). */
object MacroLocal {
    const val PAGE_NEXT = "page_next"
    const val PAGE_PREVIOUS = "page_prev"
    const val PAGE_FIRST = "page_first"

    /** Followed by the page's name: `page:Media`. */
    const val PAGE_PREFIX = "page:"
    const val KEYBOARD = "keyboard"
    const val TOUCHPAD = "touchpad"
    const val MENU = "menu"
    const val ROTATE = "rotate"
    const val CLOSE = "close"

    /** In the order the tile editor offers them; [PAGE_PREFIX] stands for "go to a page". */
    val ALL = listOf(PAGE_NEXT, PAGE_PREVIOUS, PAGE_FIRST, PAGE_PREFIX, KEYBOARD, TOUCHPAD, MENU, ROTATE, CLOSE)

    fun isKnown(action: String): Boolean =
        action in ALL && action != PAGE_PREFIX || (action.startsWith(PAGE_PREFIX) && action.length > PAGE_PREFIX.length)

    /** The page a `page:<name>` action names, or null for any other action. */
    fun pageOf(action: String): String? =
        if (action.startsWith(PAGE_PREFIX) && action.length > PAGE_PREFIX.length) action.substring(PAGE_PREFIX.length) else null
}

object MacroPadFormat {
    const val VERSION = 2

    /** A pad file says what it is with this `format`. */
    const val FILE_FORMAT = "uberdisplay-macro-pad"

    /** The `format` of a settings file, whose `macros` are a pad too. */
    private const val SETTINGS_FORMAT = "uberdisplay-settings"

    const val MAX_SPAN = 8
    const val MAX_BUTTONS = 512

    /** The colour names a tile can have. Anything else is drawn as the first. */
    val COLORS = listOf("plain", "accent", "ok", "gold", "danger", "muted", "ink", "raised")

    /** The corner marks a tile can have. */
    val BADGES = listOf("key", "text", "script", "program", "link", "pc", "device")

    private val KNOWN = setOf(
        "label", "keys", "color", "icon", "page", "group", "w", "h", "text", "local", "hostAction",
        "repeat", "managed", "sub", "badge"
    )

    /** [name] when it is a colour this app draws, else "plain". */
    fun colorOf(name: String): String = if (name in COLORS) name else COLORS[0]

    /**
     * True when pressing [button] can do something: a host action with an id, a local
     * action, text, or a shortcut the sender can play. Buttons that cannot are dropped when a
     * pad is imported or received.
     */
    fun usable(button: MacroButton): Boolean = when (button.kind) {
        MacroKind.HOST, MacroKind.LOCAL, MacroKind.TEXT -> true
        MacroKind.KEYS -> !Macro.parse(button.keys).isNullOrEmpty()
    }

    // region reading

    /** The pad in [text], or null when the text is not a pad (not JSON, or no list of buttons). */
    fun parse(text: String): List<MacroButton>? {
        val root = try {
            HelpJson.parse(text)
        } catch (_: HelpJson.ParseException) {
            return null
        } catch (_: StackOverflowError) {
            // Brackets nested thousands deep: not a pad.
            return null
        }
        return fromValue(root)
    }

    /** The pad in a parsed JSON value: an array of buttons or the object that wraps one. */
    fun fromValue(root: Any?): List<MacroButton>? = when (root) {
        is List<*> -> root.mapNotNull { button(it) }.take(MAX_BUTTONS)
        is Map<*, *> -> fromWrapper(root)
        else -> null
    }

    private fun fromWrapper(root: Map<*, *>): List<MacroButton>? {
        // A settings file carries its pad as "macros".
        val list = (root["buttons"] ?: root["macros"]) as? List<*> ?: return null
        val ids = ArrayList<String>()
        val titles = ArrayList<String>()
        for (page in root["pages"] as? List<*> ?: emptyList<Any?>()) {
            when (page) {
                is String -> {
                    ids.add(page)
                    titles.add(page)
                }
                is Map<*, *> -> {
                    val title = (page["title"] ?: page["name"] ?: page["label"]) as? String
                    val id = page["id"] as? String ?: title ?: continue
                    ids.add(id)
                    titles.add(title ?: id)
                }
            }
        }
        val buttons = ArrayList<MacroButton>()
        for (raw in list) {
            var button = button(raw) ?: continue
            val page = (raw as Map<*, *>)["page"]
            val index = when (page) {
                is String -> ids.indexOf(page).takeIf { it >= 0 } ?: titles.indexOf(page)
                is Double -> if (page == Math.floor(page) && page >= 0 && page < ids.size) page.toInt() else -1
                else -> -1
            }
            if (index >= 0) button = button.copy(page = titles[index])
            buttons.add(button)
        }
        // Listed pages first and in their order, then the others as they first appear.
        val order = LinkedHashMap<String, Int>()
        for (title in titles) order.getOrPut(title) { order.size }
        for (button in buttons) order.getOrPut(button.page) { order.size }
        return buttons.sortedBy { order.getValue(it.page) }.take(MAX_BUTTONS)
    }

    private fun button(raw: Any?): MacroButton? {
        val item = raw as? Map<*, *> ?: return null
        fun text(name: String) = item[name] as? String ?: ""
        fun span(name: String): Int {
            val value = item[name] as? Double ?: return 1
            return if (value == Math.floor(value)) value.coerceIn(1.0, MAX_SPAN.toDouble()).toInt() else 1
        }
        val extras = LinkedHashMap<String, Any?>()
        for ((key, value) in item) if (key is String && key !in KNOWN) extras[key] = value
        return MacroButton(
            label = text("label"),
            keys = text("keys"),
            color = (item["color"] as? String)?.takeIf { it.isNotEmpty() } ?: "plain",
            icon = text("icon"),
            page = text("page"),
            group = text("group"),
            w = span("w"),
            h = span("h"),
            text = text("text"),
            local = text("local"),
            hostAction = text("hostAction"),
            repeat = item["repeat"] == true,
            managed = item["managed"] == true,
            sub = text("sub"),
            badge = text("badge"),
            extras = extras
        )
    }

    // endregion

    // region writing

    /** One button as JSON members, unknown fields first so a known field always wins. */
    fun toValue(button: MacroButton): Map<String, Any?> {
        val out = LinkedHashMap<String, Any?>()
        for ((key, value) in button.extras) if (key !in KNOWN) out[key] = value
        out["label"] = button.label
        out["keys"] = button.keys
        out["color"] = button.color
        if (button.icon.isNotEmpty()) out["icon"] = button.icon
        if (button.page.isNotEmpty()) out["page"] = button.page
        if (button.group.isNotEmpty()) out["group"] = button.group
        if (button.w != 1) out["w"] = button.w
        if (button.h != 1) out["h"] = button.h
        if (button.text.isNotEmpty()) out["text"] = button.text
        if (button.local.isNotEmpty()) out["local"] = button.local
        if (button.hostAction.isNotEmpty()) out["hostAction"] = button.hostAction
        if (button.repeat) out["repeat"] = true
        if (button.managed) out["managed"] = true
        if (button.sub.isNotEmpty()) out["sub"] = button.sub
        if (button.badge.isNotEmpty()) out["badge"] = button.badge
        return out
    }

    /** The pad as the stored JSON array. */
    fun write(buttons: List<MacroButton>): String = json(buttons.map { toValue(it) })

    /** The pad as a file of its own: the array inside an object that says what it is. */
    fun writeFile(buttons: List<MacroButton>): String = json(
        linkedMapOf("format" to FILE_FORMAT, "version" to VERSION, "buttons" to buttons.map { toValue(it) })
    )

    /** [value] (maps, lists, strings, numbers, booleans, null) as compact JSON. */
    fun json(value: Any?): String = StringBuilder().also { append(it, value) }.toString()

    private fun append(out: StringBuilder, value: Any?) {
        when (value) {
            null -> out.append("null")
            is String -> quote(out, value)
            is Boolean -> out.append(value)
            is Double -> when {
                value.isNaN() || value.isInfinite() -> out.append("null")
                value == Math.floor(value) && Math.abs(value) < 1e15 -> out.append(value.toLong())
                else -> out.append(value)
            }
            is Float -> append(out, value.toDouble())
            is Number -> out.append(value.toLong())
            is Map<*, *> -> {
                out.append('{')
                var first = true
                for ((key, member) in value) {
                    if (!first) out.append(',')
                    first = false
                    quote(out, key.toString())
                    out.append(':')
                    append(out, member)
                }
                out.append('}')
            }
            is Iterable<*> -> {
                out.append('[')
                var first = true
                for (member in value) {
                    if (!first) out.append(',')
                    first = false
                    append(out, member)
                }
                out.append(']')
            }
            else -> quote(out, value.toString())
        }
    }

    private fun quote(out: StringBuilder, text: String) {
        out.append('"')
        for (c in text) {
            when {
                c == '"' -> out.append("\\\"")
                c == '\\' -> out.append("\\\\")
                c == '\n' -> out.append("\\n")
                c == '\r' -> out.append("\\r")
                c == '\t' -> out.append("\\t")
                c < ' ' || c == '\u2028' || c == '\u2029' -> out.append("\\u").append("%04x".format(c.code))
                else -> out.append(c)
            }
        }
        out.append('"')
    }

    // endregion

    // region import

    /** Why a file is not taken as a pad. */
    enum class ImportError { TOO_LARGE, NOT_JSON, NOT_A_PAD, NO_BUTTONS }

    /**
     * What a file would bring. [buttons] are the ones that can do something; [dropped] counts
     * the entries that cannot (not an object, or nothing to send). [managed] of them are
     * buttons defined on a PC, which only that PC's host can run.
     */
    class Import(val buttons: List<MacroButton>, val dropped: Int, val error: ImportError? = null) {
        val managed: Int get() = buttons.count { it.isManaged }
    }

    const val MAX_IMPORT_BYTES = 1024 * 1024

    /**
     * Checks a file chosen for import. Taken: a pad file, a bare array of buttons, the
     * wrapped form, and a settings file (its `macros`). A file of another `format`, without a
     * list of buttons, or with none that can be used, is refused with the reason.
     */
    fun validateImport(bytes: ByteArray): Import {
        if (bytes.size > MAX_IMPORT_BYTES) return Import(emptyList(), 0, ImportError.TOO_LARGE)
        var text = String(bytes, Charsets.UTF_8)
        // Editors on Windows like to put a byte order mark in front.
        if (text.startsWith('\uFEFF')) text = text.substring(1)
        val root = try {
            HelpJson.parse(text)
        } catch (_: HelpJson.ParseException) {
            return Import(emptyList(), 0, ImportError.NOT_JSON)
        } catch (_: StackOverflowError) {
            return Import(emptyList(), 0, ImportError.NOT_JSON)
        }
        if (root is Map<*, *>) {
            val format = root["format"]
            if (format != null && format != FILE_FORMAT && format != SETTINGS_FORMAT) {
                return Import(emptyList(), 0, ImportError.NOT_A_PAD)
            }
        }
        val all = fromValue(root) ?: return Import(emptyList(), 0, ImportError.NOT_A_PAD)
        val entries = when (root) {
            is List<*> -> root.size
            is Map<*, *> -> ((root["buttons"] ?: root["macros"]) as? List<*>)?.size ?: 0
            else -> 0
        }
        val kept = all.filter { usable(it) }
        if (kept.isEmpty()) return Import(emptyList(), entries, ImportError.NO_BUTTONS)
        return Import(kept, entries - kept.size)
    }

    // endregion
}

/** Changes to a pad made on the device. Host-managed buttons are never changed here. */
object MacroPadEdit {
    /**
     * Moves the button at [from] to where the button at [to] is. The moved button joins the
     * page and group of the one it was dropped on, so dragging also moves between pages.
     */
    fun move(buttons: List<MacroButton>, from: Int, to: Int): List<MacroButton> {
        if (from !in buttons.indices || to !in buttons.indices || from == to) return buttons
        val target = buttons[to]
        val out = buttons.toMutableList()
        val moved = out.removeAt(from).copy(page = target.page, group = target.group)
        out.add(to, moved)
        return out
    }

    /** The pages of a pad in the order they are shown: by first use. */
    fun pages(buttons: List<MacroButton>): List<String> = buttons.map { it.page }.distinct()
}
