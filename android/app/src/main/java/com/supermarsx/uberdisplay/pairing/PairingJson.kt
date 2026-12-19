package com.supermarsx.uberdisplay.pairing

/**
 * Just enough JSON for the two pairing lines: writing strings, and reading one object.
 * `org.json` would do on a device but is not there in plain JVM tests, and this keeps the
 * exchange free of Android types.
 */
object PairingJson {
    private const val MAX_DEPTH = 8

    /** [text] as a JSON string, quotes included. */
    fun quote(text: String): String {
        val out = StringBuilder(text.length + 2)
        out.append('"')
        for (ch in text) {
            when {
                ch == '"' -> out.append("\\\"")
                ch == '\\' -> out.append("\\\\")
                ch == '\n' -> out.append("\\n")
                ch == '\r' -> out.append("\\r")
                ch == '\t' -> out.append("\\t")
                ch < ' ' || ch == '\u007f' || ch == '\u2028' || ch == '\u2029' ->
                    out.append("\\u").append("%04x".format(ch.code))
                else -> out.append(ch)
            }
        }
        return out.append('"').toString()
    }

    /**
     * The members of the JSON object in [text]; null when it is not exactly one object.
     * Values are String, Boolean, Double, List, Map or null.
     */
    fun parseObject(text: String): Map<String, Any?>? = try {
        val reader = Reader(text)
        reader.skipSpace()
        val value = reader.value(0)
        reader.skipSpace()
        @Suppress("UNCHECKED_CAST")
        if (reader.atEnd() && value is Map<*, *>) value as Map<String, Any?> else null
    } catch (_: Malformed) {
        null
    }

    private class Malformed : Exception()

    private class Reader(private val text: String) {
        private var at = 0

        fun atEnd() = at >= text.length

        fun skipSpace() {
            while (at < text.length && (text[at] == ' ' || text[at] == '\t' || text[at] == '\n' || text[at] == '\r')) at++
        }

        private fun peek(): Char = if (at < text.length) text[at] else throw Malformed()

        private fun expect(ch: Char) {
            if (peek() != ch) throw Malformed()
            at++
        }

        private fun word(word: String) {
            if (!text.startsWith(word, at)) throw Malformed()
            at += word.length
        }

        fun value(depth: Int): Any? {
            if (depth > MAX_DEPTH) throw Malformed()
            return when (val ch = peek()) {
                '{' -> obj(depth)
                '[' -> list(depth)
                '"' -> string()
                't' -> { word("true"); true }
                'f' -> { word("false"); false }
                'n' -> { word("null"); null }
                else -> if (ch == '-' || ch in '0'..'9') number() else throw Malformed()
            }
        }

        private fun obj(depth: Int): Map<String, Any?> {
            expect('{')
            val out = LinkedHashMap<String, Any?>()
            skipSpace()
            if (peek() == '}') { at++; return out }
            while (true) {
                skipSpace()
                val key = string()
                skipSpace()
                expect(':')
                skipSpace()
                out[key] = value(depth + 1)
                skipSpace()
                if (peek() == ',') { at++; continue }
                expect('}')
                return out
            }
        }

        private fun list(depth: Int): List<Any?> {
            expect('[')
            val out = ArrayList<Any?>()
            skipSpace()
            if (peek() == ']') { at++; return out }
            while (true) {
                skipSpace()
                out.add(value(depth + 1))
                skipSpace()
                if (peek() == ',') { at++; continue }
                expect(']')
                return out
            }
        }

        private fun string(): String {
            expect('"')
            val out = StringBuilder()
            while (true) {
                val ch = peek()
                at++
                when {
                    ch == '"' -> return out.toString()
                    ch < ' ' -> throw Malformed()
                    ch != '\\' -> out.append(ch)
                    else -> {
                        val escaped = peek()
                        at++
                        when (escaped) {
                            '"', '\\', '/' -> out.append(escaped)
                            'b' -> out.append('\b')
                            'f' -> out.append('\u000c')
                            'n' -> out.append('\n')
                            'r' -> out.append('\r')
                            't' -> out.append('\t')
                            'u' -> {
                                if (at + 4 > text.length) throw Malformed()
                                var code = 0
                                for (i in 0 until 4) {
                                    val digit = text[at + i]
                                    val value = when (digit) {
                                        in '0'..'9' -> digit - '0'
                                        in 'a'..'f' -> digit - 'a' + 10
                                        in 'A'..'F' -> digit - 'A' + 10
                                        else -> throw Malformed()
                                    }
                                    code = code * 16 + value
                                }
                                at += 4
                                out.append(code.toChar())
                            }
                            else -> throw Malformed()
                        }
                    }
                }
            }
        }

        private fun number(): Double {
            val start = at
            while (at < text.length && (text[at] in '0'..'9' || text[at] in "+-.eE")) at++
            return text.substring(start, at).toDoubleOrNull() ?: throw Malformed()
        }
    }
}
