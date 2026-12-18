package com.supermarsx.uberdisplay.settings

import java.text.Normalizer

/** Matching and ranking for the settings search. No Android types, so it runs in plain JVM tests. */
object SettingsSearch {
    data class Entry(
        val key: String,
        /** The preference XML (tab) the setting lives on. */
        val screen: Int,
        val tab: String,
        val category: String,
        val title: String,
        val summary: String,
        /** Extra words worth matching, such as the choices of a list. */
        val extra: String = "",
        /** True when the stored value differs from the default in the XML. */
        val changed: Boolean = false
    ) {
        val breadcrumb: String get() = if (category.isBlank()) tab else "$tab \u203A $category"
    }

    /**
     * Lower-cases and strips accents one character at a time, so positions in the result
     * line up with positions in [text].
     */
    fun fold(text: String): String {
        val out = StringBuilder(text.length)
        for (c in text) {
            if (c.code < 128) {
                out.append(c.lowercaseChar())
                continue
            }
            val base = Normalizer.normalize(c.toString(), Normalizer.Form.NFD)
                .firstOrNull { Character.getType(it) != Character.NON_SPACING_MARK.toInt() } ?: c
            out.append(base.lowercaseChar())
        }
        return out.toString()
    }

    fun tokens(query: String): List<String> = fold(query).split(Regex("\\s+")).filter { it.isNotEmpty() }

    /**
     * Entries matching every word of [query], best first; ties keep their original order.
     * With [changedOnly] only settings that differ from their default are considered, and
     * an empty query then lists all of them.
     */
    fun search(entries: List<Entry>, query: String, changedOnly: Boolean = false): List<Entry> {
        val words = tokens(query)
        val pool = if (changedOnly) entries.filter { it.changed } else entries
        if (words.isEmpty()) return if (changedOnly) pool else emptyList()
        val scored = ArrayList<Pair<Int, Entry>>()
        for (entry in pool) {
            val title = fold(entry.title)
            val place = fold(entry.category + " " + entry.tab)
            val summary = fold(entry.summary)
            val extra = fold(entry.extra)
            var total = 0
            var matched = true
            for (word in words) {
                val score = when {
                    startsWord(title, word) -> 0
                    title.contains(word) -> 1
                    place.contains(word) -> 2
                    summary.contains(word) -> 3
                    extra.contains(word) -> 4
                    else -> -1
                }
                if (score < 0) {
                    matched = false
                    break
                }
                total += score
            }
            if (matched) scored.add(total to entry)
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

    /** Where the words of [query] occur in [text], merged and in order, for highlighting. */
    fun highlights(text: String, query: String): List<IntRange> {
        val folded = fold(text)
        val found = ArrayList<IntRange>()
        for (word in tokens(query)) {
            var at = folded.indexOf(word)
            while (at >= 0) {
                found.add(at until at + word.length)
                at = folded.indexOf(word, at + word.length)
            }
        }
        if (found.isEmpty()) return found
        found.sortBy { it.first }
        val merged = ArrayList<IntRange>()
        var current = found[0]
        for (range in found.drop(1)) {
            current = if (range.first <= current.last + 1) {
                current.first..maxOf(current.last, range.last)
            } else {
                merged.add(current)
                range
            }
        }
        merged.add(current)
        return merged
    }
}
