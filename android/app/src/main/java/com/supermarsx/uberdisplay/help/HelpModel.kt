package com.supermarsx.uberdisplay.help

/**
 * The documentation bundle (`assets/help/help.json`) as plain values. It is written by
 * `pc/scripts/help.mjs` from `docs/content/` and is the same file the Windows host reads.
 * Nothing here touches Android, so it runs in plain JVM tests.
 */
object HelpModel {
    /** A run of text. [to] is a link target: `topic:<id>[#heading]`, `android:<target>`, `host:<path>` or `https://…`. */
    data class Span(
        val text: String,
        val bold: Boolean = false,
        val italic: Boolean = false,
        val code: Boolean = false,
        val to: String? = null
    )

    sealed class Block {
        data class Heading(val level: Int, val id: String, val spans: List<Span>) : Block()
        data class Paragraph(val spans: List<Span>) : Block()
        data class Items(val ordered: Boolean, val items: List<List<Span>>) : Block()
        data class Table(val head: List<List<Span>>, val rows: List<List<List<Span>>>) : Block()
        data class Note(val warning: Boolean, val spans: List<Span>) : Block()
        data class Code(val text: String) : Block()
    }

    data class Link(val to: String, val label: String)

    data class Topic(
        val id: String,
        val title: String,
        val section: String,
        val keywords: List<String>,
        /** `android`, `host` or `both`. */
        val platforms: String,
        /** "Open related setting" targets from the front matter. */
        val links: List<Link>,
        val blocks: List<Block>
    ) {
        val headings: List<Block.Heading> get() = blocks.filterIsInstance<Block.Heading>()
    }

    class Bundle(val sections: List<String>, val topics: List<Topic>, val index: HelpSearch.Index) {
        private val byId = topics.withIndex().associate { it.value.id to it.index }

        fun topic(id: String): Topic? = byId[id]?.let { topics[it] }

        /** Why [target] cannot be followed, or null when it can. Mirrors the generator's check. */
        fun linkProblem(target: String): String? = when {
            target.startsWith("topic:") -> {
                val id = target.substring(6).substringBefore('#')
                val anchor = target.substringAfter('#', "")
                val topic = topic(id)
                when {
                    topic == null -> "no topic \"$id\""
                    anchor.isNotEmpty() && topic.headings.none { it.id == anchor } -> "topic \"$id\" has no heading \"$anchor\""
                    else -> null
                }
            }
            target.startsWith("android:") ->
                if (HelpLinks.isKnown(target.substring(8))) null else "no screen for \"$target\""
            target.startsWith("host:") || target.startsWith("https://") -> null
            else -> "unknown kind of link \"$target\""
        }

        /** Every link target in the bundle, with the id of the topic it is in. */
        fun allLinks(): List<Pair<String, String>> {
            val out = ArrayList<Pair<String, String>>()
            for (topic in topics) {
                for (link in topic.links) out.add(topic.id to link.to)
                for (block in topic.blocks) {
                    val spans: List<Span> = when (block) {
                        is Block.Heading -> block.spans
                        is Block.Paragraph -> block.spans
                        is Block.Note -> block.spans
                        is Block.Items -> block.items.flatten()
                        is Block.Table -> block.head.flatten() + block.rows.flatten().flatten()
                        is Block.Code -> emptyList()
                    }
                    for (span in spans) span.to?.let { out.add(topic.id to it) }
                }
            }
            return out
        }
    }

    /** Plain text of spans, for headings and accessibility. */
    fun text(spans: List<Span>): String = spans.joinToString("") { it.text }

    /** Reads the bundle. Throws [HelpJson.ParseException] when the text is not a bundle. */
    fun parse(json: String): Bundle {
        val root = HelpJson.parse(json).asMap("the document")
        val version = (root["version"] as? Double)?.toInt()
        if (version != 1) throw HelpJson.ParseException("Unknown help bundle version $version")
        val topics = root["topics"].asList("topics").map { topic(it.asMap("a topic")) }
        val index = root["index"].asMap("index")
        val entries = index["entries"].asList("entries").map {
            val entry = it.asMap("an entry")
            HelpSearch.Entry(
                topic = entry.int("t"),
                anchor = entry.string("a"),
                heading = entry.string("h"),
                text = entry.string("x")
            )
        }
        val tokens = index["tokens"].asList("tokens").map { it as? String ?: throw HelpJson.ParseException("A token is not text") }
        val postings = index["postings"].asList("postings").map { list ->
            val values = list.asList("postings")
            IntArray(values.size) { i -> (values[i] as? Double)?.toInt() ?: throw HelpJson.ParseException("A posting is not a number") }
        }
        if (tokens.size != postings.size) throw HelpJson.ParseException("Tokens and postings differ in length")
        return Bundle(
            sections = root["sections"].asList("sections").map { it.toString() },
            topics = topics,
            index = HelpSearch.Index(
                entries = entries,
                tokens = tokens.toTypedArray(),
                postings = postings.toTypedArray(),
                titles = topics.map { it.title },
                platforms = topics.map { it.platforms }
            )
        )
    }

    private fun topic(map: Map<String, Any?>): Topic = Topic(
        id = map.string("id"),
        title = map.string("title"),
        section = map.string("section"),
        keywords = map["keywords"].asList("keywords").map { it.toString() },
        platforms = map.string("platforms"),
        links = map["links"].asList("links").map {
            val link = it.asMap("a link")
            Link(link.string("to"), link.string("label"))
        },
        blocks = map["blocks"].asList("blocks").map { block(it.asMap("a block")) }
    )

    private fun block(map: Map<String, Any?>): Block = when (val kind = map.string("k")) {
        "h" -> Block.Heading(map.int("l"), map.string("id"), spans(map["s"]))
        "p" -> Block.Paragraph(spans(map["s"]))
        "ul", "ol" -> Block.Items(kind == "ol", map["items"].asList("items").map { spans(it) })
        "table" -> Block.Table(
            head = map["head"].asList("head").map { spans(it) },
            rows = map["rows"].asList("rows").map { row -> row.asList("a row").map { spans(it) } }
        )
        "note" -> Block.Note(map.string("tone") == "warning", spans(map["s"]))
        "code" -> Block.Code(map.string("text"))
        else -> throw HelpJson.ParseException("Unknown block kind \"$kind\"")
    }

    private fun spans(value: Any?): List<Span> = value.asList("spans").map {
        val span = it.asMap("a span")
        Span(
            text = span.string("t"),
            bold = span["b"] != null,
            italic = span["i"] != null,
            code = span["c"] != null,
            to = span["to"] as? String
        )
    }

    @Suppress("UNCHECKED_CAST")
    private fun Any?.asMap(what: String): Map<String, Any?> =
        this as? Map<String, Any?> ?: throw HelpJson.ParseException("Expected an object for $what")

    private fun Any?.asList(what: String): List<Any?> =
        this as? List<Any?> ?: throw HelpJson.ParseException("Expected a list for $what")

    private fun Map<String, Any?>.string(name: String): String =
        this[name] as? String ?: throw HelpJson.ParseException("Expected text for \"$name\"")

    private fun Map<String, Any?>.int(name: String): Int =
        (this[name] as? Double)?.toInt() ?: throw HelpJson.ParseException("Expected a number for \"$name\"")
}
