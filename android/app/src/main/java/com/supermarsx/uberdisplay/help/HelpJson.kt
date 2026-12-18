package com.supermarsx.uberdisplay.help

/**
 * A small JSON reader for the help bundle. Objects become [Map], arrays [List], numbers
 * [Double], and the rest [String], [Boolean] or null. No Android types, so the bundle can be
 * read in plain JVM tests, where `org.json` is not available.
 */
object HelpJson {
    class ParseException(message: String) : Exception(message)

    fun parse(text: String): Any? {
        val reader = Reader(text)
        val value = reader.value()
        reader.skipSpace()
        if (reader.at < text.length) throw ParseException("Text after the end of the document at ${reader.at}")
        return value
    }

    private class Reader(private val text: String) {
        var at = 0

        fun skipSpace() {
            while (at < text.length && text[at].let { it == ' ' || it == '\n' || it == '\r' || it == '\t' }) at++
        }

        fun value(): Any? {
            skipSpace()
            if (at >= text.length) throw ParseException("Unexpected end of the document")
            return when (val c = text[at]) {
                '{' -> obj()
                '[' -> array()
                '"' -> string()
                't' -> word("true", true)
                'f' -> word("false", false)
                'n' -> word("null", null)
                else -> if (c == '-' || c in '0'..'9') number() else throw ParseException("Unexpected '$c' at $at")
            }
        }

        private fun word(word: String, value: Any?): Any? {
            if (!text.startsWith(word, at)) throw ParseException("Unexpected text at $at")
            at += word.length
            return value
        }

        private fun number(): Double {
            val start = at
            while (at < text.length && text[at].let { it in '0'..'9' || it == '-' || it == '+' || it == '.' || it == 'e' || it == 'E' }) at++
            return text.substring(start, at).toDoubleOrNull() ?: throw ParseException("Bad number at $start")
        }

        private fun string(): String {
            at++ // the opening quote
            val out = StringBuilder()
            while (true) {
                if (at >= text.length) throw ParseException("A string is not closed")
                val c = text[at++]
                when (c) {
                    '"' -> return out.toString()
                    '\\' -> {
                        if (at >= text.length) throw ParseException("A string is not closed")
                        when (val escaped = text[at++]) {
                            '"', '\\', '/' -> out.append(escaped)
                            'n' -> out.append('\n')
                            't' -> out.append('\t')
                            'r' -> out.append('\r')
                            'b' -> out.append('\b')
                            'f' -> out.append('\u000C')
                            'u' -> {
                                if (at + 4 > text.length) throw ParseException("Bad \\u escape at $at")
                                val code = text.substring(at, at + 4).toIntOrNull(16)
                                    ?: throw ParseException("Bad \\u escape at $at")
                                out.append(code.toChar())
                                at += 4
                            }
                            else -> throw ParseException("Bad escape '\\$escaped' at $at")
                        }
                    }
                    else -> out.append(c)
                }
            }
        }

        private fun array(): List<Any?> {
            at++
            val out = ArrayList<Any?>()
            skipSpace()
            if (at < text.length && text[at] == ']') {
                at++
                return out
            }
            while (true) {
                out.add(value())
                skipSpace()
                if (at >= text.length) throw ParseException("An array is not closed")
                when (text[at++]) {
                    ',' -> Unit
                    ']' -> return out
                    else -> throw ParseException("Expected , or ] at ${at - 1}")
                }
            }
        }

        private fun obj(): Map<String, Any?> {
            at++
            val out = LinkedHashMap<String, Any?>()
            skipSpace()
            if (at < text.length && text[at] == '}') {
                at++
                return out
            }
            while (true) {
                skipSpace()
                if (at >= text.length || text[at] != '"') throw ParseException("Expected a name at $at")
                val name = string()
                skipSpace()
                if (at >= text.length || text[at] != ':') throw ParseException("Expected : at $at")
                at++
                out[name] = value()
                skipSpace()
                if (at >= text.length) throw ParseException("An object is not closed")
                when (text[at++]) {
                    ',' -> Unit
                    '}' -> return out
                    else -> throw ParseException("Expected , or } at ${at - 1}")
                }
            }
        }
    }
}
