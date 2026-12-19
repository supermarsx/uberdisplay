package com.supermarsx.uberdisplay.diagnostics

/**
 * Replaces what identifies a device or a network in report text with placeholders:
 * IP addresses become `<addr-1>`, `<addr-2>`…, ids (long hex strings, UUIDs, MAC addresses,
 * serial numbers) become `<id-1>`…, and the given names become `<name-1>`….
 *
 * One instance keeps its table, so a value gets the same placeholder every time it is seen,
 * across sections and across refreshes of the same screen. Ports, version numbers and picture
 * sizes are left alone, and so are loopback addresses (127.x.x.x, ::1) and 0.0.0.0, which
 * say how a PC connected without identifying anything.
 *
 * Not thread-safe; use one instance from one thread.
 */
class Redactor(names: Collection<String> = emptyList(), ids: Collection<String> = emptyList()) {
    private val names = names.map { it.trim() }.filter { it.length >= MIN_NAME_LENGTH }
        .distinct().sortedByDescending { it.length }
    private val ids = ids.map { it.trim() }.filter { it.length >= MIN_NAME_LENGTH }
        .distinct().sortedByDescending { it.length }

    private val addressTable = LinkedHashMap<String, String>()
    private val idTable = LinkedHashMap<String, String>()
    private val nameTable = LinkedHashMap<String, String>()

    fun redact(text: String): String {
        var out = text
        for (name in names) out = replaceLiteral(out, name) { placeholder(nameTable, "name", it) }
        for (id in ids) out = replaceLiteral(out, id) { placeholder(idTable, "id", it) }
        out = UUID.replace(out) { placeholder(idTable, "id", it.value) }
        out = MAC.replace(out) { placeholder(idTable, "id", it.value) }
        out = IPV6_CANDIDATE.replace(out) { match ->
            val address = match.groupValues[1]
            if (isIpv6(address) && !isLoopbackV6(address)) {
                // The zone ("%wlan0") names an interface, not a device; it stays readable.
                placeholder(addressTable, "addr", address) + match.groupValues[2]
            } else {
                match.value
            }
        }
        out = IPV4.replace(out) { match ->
            val parts = match.value.split('.')
            val valid = parts.all { it.length <= 3 && it.toInt() <= 255 }
            val kept = parts[0] == "127" || match.value == "0.0.0.0"
            if (valid && !kept) placeholder(addressTable, "addr", match.value) else match.value
        }
        out = LONG_HEX.replace(out) { placeholder(idTable, "id", it.value) }
        out = SERIAL.replace(out) { match ->
            val value = match.value
            val digits = value.count(Char::isDigit)
            if (digits >= 2 && value.length - digits >= 2) placeholder(idTable, "id", value) else value
        }
        return out
    }

    private fun placeholder(table: MutableMap<String, String>, kind: String, value: String): String =
        table.getOrPut(value.lowercase()) { "<$kind-${table.size + 1}>" }

    /** Replaces [literal] where it stands on its own, not inside a longer word. */
    private fun replaceLiteral(text: String, literal: String, with: (String) -> String): String {
        if (!text.contains(literal, ignoreCase = true)) return text
        val out = StringBuilder()
        var from = 0
        while (true) {
            val at = text.indexOf(literal, from, ignoreCase = true)
            if (at < 0) break
            val end = at + literal.length
            val before = if (at > 0) text[at - 1] else ' '
            val after = if (end < text.length) text[end] else ' '
            if (before.isLetterOrDigit() || after.isLetterOrDigit()) {
                out.append(text, from, at + 1)
                from = at + 1
                continue
            }
            out.append(text, from, at).append(with(literal))
            from = end
        }
        return out.append(text, from, text.length).toString()
    }

    companion object {
        private const val MIN_NAME_LENGTH = 2

        private val IPV4 = Regex("""(?<![\w.])\d{1,3}(?:\.\d{1,3}){3}(?![\w]|\.\d)""")

        /** Anything shaped like groups of hex digits and colons; [isIpv6] decides. */
        private val IPV6_CANDIDATE = Regex(
            """(?<![0-9A-Za-z:.])((?:[0-9A-Fa-f]{0,4}:){2,7}[0-9A-Fa-f]{0,4})(%[0-9A-Za-z_-]+)?(?![0-9A-Za-z:]|\.\d)"""
        )
        private val MAC = Regex("""(?<![0-9A-Za-z:])[0-9A-Fa-f]{2}(?:[:-][0-9A-Fa-f]{2}){5}(?![0-9A-Za-z:-])""")
        private val UUID = Regex(
            """(?<![0-9A-Za-z])[0-9A-Fa-f]{8}-[0-9A-Fa-f]{4}-[0-9A-Fa-f]{4}-[0-9A-Fa-f]{4}-[0-9A-Fa-f]{12}(?![0-9A-Za-z])"""
        )

        /** 16 or more hex digits with at least one digit, such as a 32-hex device id. */
        private val LONG_HEX = Regex("""(?<![0-9A-Za-z])(?=[0-9A-Fa-f]*\d)[0-9A-Fa-f]{16,}(?![0-9A-Za-z])""")

        /** Capital letters and digits, ten or more, such as a USB serial number. */
        private val SERIAL = Regex("""(?<![0-9A-Za-z])[A-Z0-9]{10,}(?![0-9A-Za-z])""")

        /**
         * True for a written IPv6 address: eight groups of one to four hex digits, or fewer
         * with one `::`. Times such as 12:30:05 are not addresses.
         */
        fun isIpv6(text: String): Boolean {
            if (text.none { it != ':' }) return false
            val gap = text.indexOf("::")
            if (gap >= 0 && text.indexOf("::", gap + 1) >= 0) return false
            fun groups(part: String): List<String>? {
                if (part.isEmpty()) return emptyList()
                val found = part.split(':')
                return if (found.all { it.length in 1..4 }) found else null
            }
            if (gap < 0) return groups(text)?.size == 8
            val head = groups(text.substring(0, gap)) ?: return false
            val tail = groups(text.substring(gap + 2)) ?: return false
            return head.size + tail.size <= 7
        }

        private fun isLoopbackV6(text: String): Boolean {
            val groups = text.split(':').filter { it.isNotEmpty() }
            return text.contains("::") && groups.size == 1 && groups[0].trimStart('0') == "1" ||
                groups.size == 8 && groups.dropLast(1).all { g -> g.all { it == '0' } } &&
                groups.last().trimStart('0') == "1"
        }
    }
}
