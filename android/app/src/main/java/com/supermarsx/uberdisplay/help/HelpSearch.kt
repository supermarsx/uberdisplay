package com.supermarsx.uberdisplay.help

import java.text.Normalizer
import java.util.Locale

/**
 * Search over the prebuilt index of the help bundle: ranking, typing-error tolerance and
 * snippets. The same algorithm as the Windows host's `pc/app/help/search.ts`; keep the two in
 * step. No Android types, so it runs in plain JVM tests.
 */
object HelpSearch {
    /** One searchable piece of a topic: its introduction, or the text under one heading. */
    data class Entry(val topic: Int, val anchor: String, val heading: String, val text: String)

    class Index(
        val entries: List<Entry>,
        /** Every token, sorted, so a prefix is one binary search and a walk. */
        val tokens: Array<String>,
        /** Per token: entry, weight, entry, weight… */
        val postings: Array<IntArray>,
        /** Topic titles and platforms (`android`, `host`, `both`), by topic index. */
        val titles: List<String>,
        val platforms: List<String>
    ) {
        /** Per entry: the tokens of its heading, or of the topic title for an introduction. */
        internal val names: List<List<String>> by lazy {
            entries.map { tokenize(it.heading.ifEmpty { titles[it.topic] }) }
        }
    }

    data class Hit(val entry: Int, val topic: Int, val anchor: String, val heading: String, val score: Double)

    /** Folded words to highlight: the query terms, and the tokens a misspelt term stood for. */
    data class Marks(val prefixes: List<String>, val exact: List<String>) {
        val isEmpty: Boolean get() = prefixes.isEmpty() && exact.isEmpty()
    }

    data class Result(val hits: List<Hit>, val marks: Marks)

    data class Snippet(val text: String, val ranges: List<IntRange>)

    const val NAME_BONUS = 1.5
    private const val MAX_TERMS = 8
    private const val MAX_PER_TOPIC = 3
    private val WORD = Regex("[\\p{L}\\p{N}]+(?:-[\\p{L}\\p{N}]+)*")
    private val MARKS = Regex("[\\u0300-\\u036f]")

    /** Lower case, accents removed. */
    fun fold(text: String): String =
        MARKS.replace(Normalizer.normalize(text, Normalizer.Form.NFD), "").lowercase(Locale.ROOT)

    /** A plural "s" is dropped so "keys" finds "key"; the result is always a prefix of the word. */
    fun stem(word: String): String =
        if (word.length > 3 && word.endsWith("s") && !word.endsWith("ss")) word.dropLast(1) else word

    /** The tokens of a text. "Wi-Fi" gives "wi", "fi" and "wifi", so either spelling is found. */
    fun tokenize(text: String, minLength: Int = 2): List<String> {
        val out = ArrayList<String>()
        for (match in WORD.findAll(fold(text))) {
            val parts = match.value.split('-')
            for (part in parts) {
                val token = stem(part)
                if (token.length >= minLength) out.add(token)
            }
            if (parts.size > 1) out.add(stem(parts.joinToString("")))
        }
        return out
    }

    /**
     * The words of a query. A single letter is kept only as the last word, where it is the
     * start of a word still being typed; elsewhere ("s pen") it would match half the index.
     */
    fun queryTerms(query: String): List<String> {
        val all = tokenize(query, 1)
        return all.filterIndexed { index, term -> term.length > 1 || index == all.size - 1 }
            .distinct()
            .take(MAX_TERMS)
    }

    private fun lowerBound(tokens: Array<String>, term: String): Int {
        var low = 0
        var high = tokens.size
        while (low < high) {
            val mid = (low + high) ushr 1
            if (tokens[mid] < term) low = mid + 1 else high = mid
        }
        return low
    }

    /**
     * True when [a] and [b] are within [limit] edits (insert, delete, replace, or swap of two
     * neighbours). Gives up as soon as a row exceeds the limit.
     */
    fun withinEdits(a: String, b: String, limit: Int): Boolean {
        val n = a.length
        val m = b.length
        if (kotlin.math.abs(n - m) > limit) return false
        var before = IntArray(m + 1)
        var previous = IntArray(m + 1) { it }
        var current = IntArray(m + 1)
        for (i in 1..n) {
            current[0] = i
            var best = i
            for (j in 1..m) {
                val cost = if (a[i - 1] == b[j - 1]) 0 else 1
                var value = minOf(previous[j] + 1, current[j - 1] + 1, previous[j - 1] + cost)
                if (i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1]) {
                    value = minOf(value, before[j - 2] + 1)
                }
                current[j] = value
                if (value < best) best = value
            }
            if (best > limit) return false
            val spare = before
            before = previous
            previous = current
            current = spare
        }
        return previous[m] <= limit
    }

    /**
     * Entries for [query], best first.
     *
     * Every word of the query is a prefix: "pres" finds "pressure". A word that is a whole
     * token counts in full, a prefix a little less the more is missing. A word of four
     * letters or more that matches nothing is compared with every token, allowing one typing
     * error (two from eight letters), also against the start of longer tokens. An entry must
     * match every word; when none does, entries matching some of them are listed, well below.
     * An entry whose own heading holds every word of the query is moved up.
     *
     * [platform] is `all`, `android` or `host`; topics for both always stay.
     */
    fun search(index: Index, query: String, platform: String = "all", limit: Int = 40): Result {
        val terms = queryTerms(query)
        val prefixes = ArrayList<String>()
        val exact = ArrayList<String>()
        if (terms.isEmpty()) return Result(emptyList(), Marks(prefixes, exact))

        val count = index.entries.size
        val total = DoubleArray(count)
        val matched = IntArray(count)
        val best = DoubleArray(count)
        val tokens = index.tokens
        val postings = index.postings

        fun apply(at: Int, quality: Double) {
            val list = postings[at]
            var i = 0
            while (i < list.size) {
                val value = list[i + 1] * quality
                if (value > best[list[i]]) best[list[i]] = value
                i += 2
            }
        }

        for (term in terms) {
            best.fill(0.0)
            var found = false
            var at = lowerBound(tokens, term)
            while (at < tokens.size && tokens[at].startsWith(term)) {
                val token = tokens[at]
                apply(at, if (token.length == term.length) 1.0 else 0.55 + (0.35 * term.length) / token.length)
                found = true
                at++
            }
            if (found) {
                prefixes.add(term)
            } else if (term.length >= 4) {
                val edits = if (term.length >= 8) 2 else 1
                for (i in tokens.indices) {
                    val token = tokens[i]
                    if (token.length < term.length - edits) continue
                    val whole = token.length <= term.length + edits && withinEdits(term, token, edits)
                    // A typing error in a word still being typed: compare with the token's start.
                    val start = !whole && token.length > term.length &&
                        withinEdits(term, token.substring(0, term.length), 1)
                    if (whole || start) {
                        apply(i, if (whole) 0.4 else 0.3)
                        exact.add(token)
                    }
                }
            }
            for (entry in 0 until count) {
                if (best[entry] > 0) {
                    total[entry] += best[entry]
                    matched[entry]++
                }
            }
        }

        val anyComplete = matched.any { it == terms.size }
        val candidates = ArrayList<Hit>()
        for (entry in 0 until count) {
            if (matched[entry] == 0) continue
            if (anyComplete && matched[entry] < terms.size) continue
            val item = index.entries[entry]
            val topicPlatform = index.platforms[item.topic]
            if (platform != "all" && topicPlatform != "both" && topicPlatform != platform) continue
            var score = total[entry]
            if (!anyComplete) {
                val share = matched[entry].toDouble() / terms.size
                score *= share * share
            }
            if (terms.size > 1 && terms.all { term -> index.names[entry].any { it.startsWith(term) } }) {
                score *= NAME_BONUS
            }
            candidates.add(Hit(entry, item.topic, item.anchor, item.heading, score))
        }
        candidates.sortWith(compareByDescending<Hit> { it.score }.thenBy { it.entry })

        val perTopic = HashMap<Int, Int>()
        val hits = ArrayList<Hit>()
        for (hit in candidates) {
            val used = perTopic[hit.topic] ?: 0
            if (used >= MAX_PER_TOPIC) continue
            perTopic[hit.topic] = used + 1
            hits.add(hit)
            if (hits.size >= limit) break
        }
        return Result(hits, Marks(prefixes, exact))
    }

    /** Where the marked words are in [text], in order. */
    fun highlight(text: String, marks: Marks): List<IntRange> {
        val ranges = ArrayList<IntRange>()
        if (marks.isEmpty) return ranges
        fun hit(word: String): Boolean {
            val token = stem(fold(word))
            return marks.prefixes.any { token.startsWith(it) } || token in marks.exact
        }
        for (match in WORD.findAll(text)) {
            val start = match.range.first
            val whole = match.value
            if (whole.contains('-')) {
                if (hit(whole.replace("-", ""))) {
                    ranges.add(start until start + whole.length)
                    continue
                }
                var at = start
                for (part in whole.split('-')) {
                    if (hit(part)) ranges.add(at until at + part.length)
                    at += part.length + 1
                }
            } else if (hit(whole)) {
                ranges.add(start until start + whole.length)
            }
        }
        return ranges
    }

    /**
     * About [length] characters of [text] around the first marked word, cut at word
     * boundaries, with the ranges to highlight inside it. Without a marked word: the start.
     */
    fun snippet(text: String, marks: Marks, length: Int = 170): Snippet {
        val all = highlight(text, marks)
        var from = 0
        if (all.isNotEmpty() && all[0].first > length / 3) {
            from = all[0].first - length / 4
            val space = text.indexOf(' ', from)
            from = if (space >= 0 && space < all[0].first) space + 1 else all[0].first
        }
        var to = minOf(text.length, from + length)
        if (to < text.length) {
            val space = text.lastIndexOf(' ', to)
            if (space > from + length / 2) to = space
        }
        val lead = if (from > 0) "\u2026 " else ""
        val tail = if (to < text.length) " \u2026" else ""
        val ranges = ArrayList<IntRange>()
        for (range in all) {
            if (range.first >= from && range.last < to) {
                ranges.add(range.first - from + lead.length..range.last - from + lead.length)
            }
        }
        return Snippet(lead + text.substring(from, to) + tail, ranges)
    }
}
