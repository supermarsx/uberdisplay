package com.supermarsx.uberdisplay.input

import android.graphics.Canvas
import android.graphics.Paint
import android.graphics.Path
import android.graphics.RectF

/**
 * The icons a macro pad tile can show, by name. They are line drawings made here from a few
 * strokes each (no image files, no font), on a 24 x 24 grid. A name this app does not know
 * is drawn as a diamond, so a pad made by a newer app or on the PC still shows something.
 *
 * The little language of [SHAPES]: `M x y` move, `L x y` line, `Z` close, `R l t r b rad`
 * rounded rectangle, `O cx cy r` circle, `E cx cy rx ry` oval, `D cx cy r` filled dot,
 * `a cx cy r start sweep` an arc by itself, `A ...` an arc joined to the line before it.
 */
object MacroIcons {
    private const val SPEAKER = "M 4 9 L 8 9 L 13 5 L 13 19 L 8 15 L 4 15 Z"
    private const val MIC = "R 9 3 15 13 3 a 12 11 6 0 180 M 12 17 L 12 21 M 8 21 L 16 21"

    private val SHAPES: Map<String, String> = linkedMapOf(
        "play" to "M 8 5 L 19 12 L 8 19 Z",
        "pause" to "M 8 5 L 8 19 M 16 5 L 16 19",
        "play_pause" to "M 4 6 L 12 12 L 4 18 Z M 15 6 L 15 18 M 20 6 L 20 18",
        "stop" to "R 6 6 18 18 1",
        "next" to "M 5 5 L 14 12 L 5 19 Z M 18 5 L 18 19",
        "previous" to "M 19 5 L 10 12 L 19 19 Z M 6 5 L 6 19",
        "record" to "O 12 12 7.5 D 12 12 3.2",
        "volume_up" to "$SPEAKER a 13 12 4 -45 90 a 13 12 7.5 -45 90",
        "volume_down" to "$SPEAKER a 13 12 4 -45 90",
        "mute" to "$SPEAKER M 17 9 L 22 15 M 22 9 L 17 15",
        "mic" to MIC,
        "mic_off" to "$MIC M 4 4 L 20 20",
        "camera" to "R 3 7 21 19 2 O 12 13 3.5 M 8 7 L 9.5 4.5 L 14.5 4.5 L 16 7",
        "screenshot" to "M 4 9 L 4 4 L 9 4 M 15 4 L 20 4 L 20 9 M 20 15 L 20 20 L 15 20 M 9 20 L 4 20 L 4 15 O 12 12 3",
        "power" to "a 12 13 7.5 -60 300 M 12 3 L 12 12",
        "lock" to "R 6 11 18 20 2 a 12 10.5 4 180 180 M 8 10.5 L 8 11 M 16 10.5 L 16 11",
        "home" to "M 4 12 L 12 4 L 20 12 M 6 10.5 L 6 20 L 18 20 L 18 10.5",
        "folder" to "M 3 6 L 10 6 L 12 9 L 21 9 L 21 19 L 3 19 Z",
        "file" to "M 6 3 L 14 3 L 18 7 L 18 21 L 6 21 Z M 14 3 L 14 7 L 18 7",
        "save" to "M 5 4 L 16 4 L 20 8 L 20 20 L 5 20 Z R 8 13 16 20 0 M 8 4 L 8 8 L 14 8 L 14 4",
        "copy" to "R 8 8 20 20 2 M 16 8 L 16 4 L 4 4 L 4 16 L 8 16",
        "paste" to "R 6 5 18 21 2 R 9 3 15 7 1",
        "cut" to "O 7 17 3 O 17 17 3 M 9 15 L 18 4 M 15 15 L 6 4",
        "undo" to "M 9 6 L 4 10 L 9 14 M 4 10 L 14 10 A 14 14.5 4.5 -90 180 L 8 19",
        "redo" to "M 15 6 L 20 10 L 15 14 M 20 10 L 10 10 A 10 14.5 4.5 -90 -180 L 16 19",
        "search" to "O 10.5 10.5 6 M 15 15 L 20 20",
        "settings" to "O 12 12 3.2 M 12 3 L 12 6 M 12 18 L 12 21 M 3 12 L 6 12 M 18 12 L 21 12 " +
            "M 5.6 5.6 L 7.8 7.8 M 16.2 16.2 L 18.4 18.4 M 5.6 18.4 L 7.8 16.2 M 16.2 7.8 L 18.4 5.6",
        "terminal" to "R 3 5 21 19 2 M 7 10 L 10 12.5 L 7 15 M 12 15 L 16 15",
        "code" to "M 9 7 L 4 12 L 9 17 M 15 7 L 20 12 L 15 17",
        "script" to "M 6 3 L 18 3 L 18 21 L 6 21 Z M 9 8 L 15 8 M 9 12 L 15 12 M 9 16 L 13 16",
        "globe" to "O 12 12 8.5 E 12 12 4 8.5 M 3.5 12 L 20.5 12",
        "mail" to "R 3 6 21 18 2 M 3.5 7.5 L 12 13 L 20.5 7.5",
        "chat" to "M 4 5 L 20 5 L 20 16 L 11 16 L 7 20 L 7 16 L 4 16 Z",
        "music" to "O 7 17 2.5 O 17 15 2.5 M 9.5 17 L 9.5 6 L 19.5 4 L 19.5 15",
        "keyboard" to "R 2 7 22 17 2 D 6 10.5 0.9 D 10 10.5 0.9 D 14 10.5 0.9 D 18 10.5 0.9 M 7 14 L 17 14",
        "mouse" to "R 7 3 17 21 5 M 12 3 L 12 10",
        "monitor" to "R 3 4 21 16 1.5 M 12 16 L 12 20 M 8 20 L 16 20",
        "window" to "R 3 5 21 19 1.5 M 3 9 L 21 9",
        "apps" to "R 4 4 10 10 1 R 14 4 20 10 1 R 4 14 10 20 1 R 14 14 20 20 1",
        "refresh" to "a 12 12 7.5 -30 300 M 9.5 2 L 12.5 4.5 L 9.5 7.5",
        "timer" to "O 12 12 8.5 M 12 7 L 12 12 L 15.5 14",
        "light" to "O 12 10 5.5 M 9.5 17 L 14.5 17 M 10 20 L 14 20",
        "pen" to "M 4 20 L 8 19 L 19 8 L 16 5 L 5 16 Z",
        "star" to "M 12 3 L 14.6 9 L 21 9.6 L 16.2 13.9 L 17.6 20.3 L 12 17 L 6.4 20.3 L 7.8 13.9 L 3 9.6 L 9.4 9 Z",
        "heart" to "M 4.54 11 A 8 9 4 150 210 A 16 9 4 180 210 L 12 20 Z",
        "bolt" to "M 13 2 L 5 13 L 11 13 L 10 22 L 19 10 L 13 10 Z",
        "plus" to "M 12 5 L 12 19 M 5 12 L 19 12",
        "minus" to "M 5 12 L 19 12",
        "check" to "M 5 12.5 L 10 17.5 L 19 7",
        "close" to "M 6 6 L 18 18 M 18 6 L 6 18",
        "up" to "M 12 19 L 12 5 M 6 11 L 12 5 L 18 11",
        "down" to "M 12 5 L 12 19 M 6 13 L 12 19 L 18 13",
        "left" to "M 19 12 L 5 12 M 11 6 L 5 12 L 11 18",
        "right" to "M 5 12 L 19 12 M 13 6 L 19 12 L 13 18"
    )

    /** Shown for a name that is not in [NAMES]. */
    private const val FALLBACK = "M 12 5 L 19 12 L 12 19 L 5 12 Z"

    /** Every icon name, in the order the tile editor shows them. */
    val NAMES: List<String> = SHAPES.keys.toList()

    private class Shape(val lines: Path, val dots: Path)

    private val cache = HashMap<String, Shape>()
    private val fallback by lazy { build(FALLBACK) }

    private fun shape(name: String): Shape {
        val spec = SHAPES[name] ?: return fallback
        return cache.getOrPut(name) { build(spec) }
    }

    private fun build(spec: String): Shape {
        val lines = Path()
        val dots = Path()
        val tokens = spec.split(' ').filter { it.isNotEmpty() }
        var at = 0
        fun number(): Float = tokens[at++].toFloat()
        val oval = RectF()
        while (at < tokens.size) {
            when (tokens[at++]) {
                "M" -> lines.moveTo(number(), number())
                "L" -> lines.lineTo(number(), number())
                "Z" -> lines.close()
                "R" -> {
                    oval.set(number(), number(), number(), number())
                    val radius = number()
                    lines.addRoundRect(oval, radius, radius, Path.Direction.CW)
                }
                "O" -> {
                    val cx = number()
                    val cy = number()
                    lines.addCircle(cx, cy, number(), Path.Direction.CW)
                }
                "E" -> {
                    val cx = number()
                    val cy = number()
                    val rx = number()
                    val ry = number()
                    oval.set(cx - rx, cy - ry, cx + rx, cy + ry)
                    lines.addOval(oval, Path.Direction.CW)
                }
                "D" -> {
                    val cx = number()
                    val cy = number()
                    dots.addCircle(cx, cy, number(), Path.Direction.CW)
                }
                "a", "A" -> {
                    val alone = tokens[at - 1] == "a"
                    val cx = number()
                    val cy = number()
                    val r = number()
                    oval.set(cx - r, cy - r, cx + r, cy + r)
                    lines.arcTo(oval, number(), number(), alone)
                }
            }
        }
        return Shape(lines, dots)
    }

    private val scaled = Path()
    private val matrix = android.graphics.Matrix()

    /**
     * Draws the icon called [name] centred on ([cx], [cy]), [size] across, in the colour of
     * [paint] (its style and stroke width are set here and left changed).
     */
    fun draw(canvas: Canvas, name: String, cx: Float, cy: Float, size: Float, paint: Paint) {
        val shape = shape(name)
        val scale = size / 24f
        matrix.setScale(scale, scale)
        matrix.postTranslate(cx - size / 2f, cy - size / 2f)
        paint.strokeCap = Paint.Cap.ROUND
        paint.strokeJoin = Paint.Join.ROUND
        paint.strokeWidth = (1.9f * scale).coerceAtLeast(1.5f)
        paint.style = Paint.Style.STROKE
        shape.lines.transform(matrix, scaled)
        canvas.drawPath(scaled, paint)
        if (!shape.dots.isEmpty) {
            paint.style = Paint.Style.FILL
            shape.dots.transform(matrix, scaled)
            canvas.drawPath(scaled, paint)
        }
    }
}
