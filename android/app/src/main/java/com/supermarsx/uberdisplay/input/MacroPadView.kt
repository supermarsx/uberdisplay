package com.supermarsx.uberdisplay.input

import android.annotation.SuppressLint
import android.content.Context
import android.content.SharedPreferences
import android.graphics.Canvas
import android.graphics.Paint
import android.graphics.Path
import android.graphics.RectF
import android.os.Handler
import android.os.Looper
import android.os.SystemClock
import android.text.TextPaint
import android.text.TextUtils
import android.util.AttributeSet
import android.view.MotionEvent
import android.view.VelocityTracker
import android.view.View
import android.view.ViewConfiguration
import android.widget.OverScroller
import androidx.core.content.ContextCompat
import androidx.core.graphics.ColorUtils
import androidx.preference.PreferenceManager
import com.supermarsx.uberdisplay.R
import com.supermarsx.uberdisplay.feedback.FeedbackEvent
import com.supermarsx.uberdisplay.feedback.KeyClass
import com.supermarsx.uberdisplay.feedback.KeyFeedback
import com.supermarsx.uberdisplay.protocol.DeviceProtocol
import com.supermarsx.uberdisplay.protocol.Packet
import com.supermarsx.uberdisplay.transport.TransportStatus
import com.supermarsx.uberdisplay.ui.Fonts
import kotlin.math.abs
import kotlin.math.max
import kotlin.math.min

/**
 * The macro pad drawn on a canvas: a grid of tiles laid out by [MacroGrid], with pages,
 * group headings, tiles that span cells, and a state for every phase of a press
 * ([MacroTileFeedback]). The same view is the Macro pad screen and the panel over the Second
 * screen.
 *
 * A tile's press is taken once the finger has rested on it for a moment or has come up
 * without moving; a finger that starts moving first scrolls the pad or turns the page, and
 * sends nothing. Buttons defined on the PC send only their id ([HostActionTracker]).
 */
class MacroPadView @JvmOverloads constructor(
    context: Context,
    attrs: AttributeSet? = null
) : View(context, attrs) {

    /** What the screen around the pad does for it. */
    interface Host {
        /** A local action the pad cannot do itself. True when it was done. */
        fun localAction(action: String): Boolean = false

        /** Edit mode: the tile at [index] was tapped. */
        fun editTile(index: Int) = Unit

        /** Edit mode: an empty cell of [page] and [group] was tapped. */
        fun addTile(page: String, group: String) = Unit

        /** Edit mode: the tile at [from] was dropped on the one at [to]. */
        fun moveTile(from: Int, to: Int) = Unit

        /** A short message for the user. */
        fun notice(text: CharSequence)

        /** The PC's name for "Managed by ...". */
        fun managedBy(): String

        /** The failure banner was tapped. */
        fun showHistory() = Unit
    }

    var host: Host? = null

    /** True where the pad can be edited (the Macro pad screen). */
    var canEdit = false

    /** True for the panel over the picture: it gets a backing so tiles read on any video. */
    var panel = false
        set(value) {
            field = value
            invalidate()
        }

    var editing = false
        set(value) {
            if (field == value) return
            field = value
            cancelTouches()
            invalidate()
        }

    var settings = MacroPadSettings()
        private set

    private var buttons: List<MacroButton> = emptyList()
    private var grid: MacroGrid.Result = MacroGrid.layout(emptyList(), MacroGrid.Config(1f, 1f))
    private var screen = 0
    private var scrollY = 0f

    private val density = resources.displayMetrics.density
    private val scaledDensity = resources.displayMetrics.scaledDensity
    private val handler = Handler(Looper.getMainLooper())
    private val touchSlop = ViewConfiguration.get(context).scaledTouchSlop.toFloat()
    private val scroller = OverScroller(context)
    private var velocity: VelocityTracker? = null

    private val tracker = HostActionTracker()
    private val feedback = MacroTileFeedback()
    private val historyIds = HashMap<String, Long>()
    private var gate = HostActionTracker.Gate.NOT_CONNECTED
    private var linked = false
    private var reducedMotion = false

    private var banner: String? = null
    private var bannerUntil = 0L

    // region colours and paints

    private var colorSurface = 0
    private var colorText = 0
    private var colorMuted = 0
    private var colorGold = 0
    private var colorDanger = 0
    private var colorOk = 0
    private var colorInk = 0
    private var colorScrim = 0
    private val fills = HashMap<String, Int>()

    private val fill = Paint(Paint.ANTI_ALIAS_FLAG)
    private val stroke = Paint(Paint.ANTI_ALIAS_FLAG).apply { style = Paint.Style.STROKE }
    private val iconPaint = Paint(Paint.ANTI_ALIAS_FLAG)
    private val labelPaint = TextPaint(Paint.ANTI_ALIAS_FLAG).apply { textAlign = Paint.Align.CENTER }
    private val subPaint = TextPaint(Paint.ANTI_ALIAS_FLAG).apply { textAlign = Paint.Align.CENTER }
    private val smallPaint = TextPaint(Paint.ANTI_ALIAS_FLAG)
    private val rect = RectF()
    private val clip = Path()

    private fun loadColors() {
        fun color(id: Int) = ContextCompat.getColor(context, id)
        colorSurface = color(R.color.ud_surface)
        colorText = color(R.color.ud_text)
        colorMuted = color(R.color.ud_muted)
        colorGold = color(R.color.ud_gold)
        colorDanger = color(R.color.ud_danger)
        colorOk = color(R.color.ud_ok)
        colorInk = color(R.color.ud_ink)
        colorScrim = color(R.color.ud_scrim)
        fills.clear()
        fills["plain"] = colorGold
        fills["accent"] = color(R.color.ud_lapis)
        fills["ok"] = colorOk
        fills["gold"] = colorGold
        fills["danger"] = colorDanger
        fills["muted"] = colorMuted
        fills["ink"] = color(R.color.ud_primary)
        fills["raised"] = color(R.color.ud_raised_high)
        val face = Fonts.text(context)
        labelPaint.typeface = face
        subPaint.typeface = face
        smallPaint.typeface = face
    }

    /** The colour a tile's name stands for; an unknown name is plain. */
    private fun accent(name: String): Int = fills[MacroPadFormat.colorOf(name)] ?: colorGold

    // endregion

    init {
        loadColors()
        isClickable = true
    }

    // region data and settings

    fun setButtons(list: List<MacroButton>) {
        buttons = list
        feedback.keep(list.indices.map { keyOf(it, list[it]) }.toSet())
        relayout()
    }

    fun buttons(): List<MacroButton> = buttons

    /** Reads the Macro pad settings again. */
    fun applyPrefs(prefs: SharedPreferences = PreferenceManager.getDefaultSharedPreferences(context)) {
        settings = MacroPadSettings.read(prefs)
        tracker.repeatDelayMs = settings.repeatDelayMs
        tracker.repeatIntervalMs = settings.repeatIntervalMs
        feedback.failedMs = max(1500L, settings.bannerSeconds * 1000L)
        reducedMotion = try {
            android.provider.Settings.Global.getFloat(
                context.contentResolver, android.provider.Settings.Global.ANIMATOR_DURATION_SCALE, 1f
            ) == 0f
        } catch (_: RuntimeException) {
            false
        }
        loadColors()
        relayout()
    }

    /** The name of the page on show. */
    fun currentPage(): String = grid.screens.getOrNull(screen)?.title.orEmpty()

    /** Shows the first screen of the page called [name]. False when there is no such page. */
    fun showPage(name: String): Boolean {
        val target = grid.screenOfPage(name)
        if (target < 0) return false
        showScreen(target)
        return true
    }

    private fun showScreen(index: Int) {
        val count = grid.screens.size
        screen = ((index % count) + count) % count
        scrollY = 0f
        scroller.forceFinished(true)
        invalidate()
    }

    private fun keyOf(index: Int, button: MacroButton): String =
        if (button.kind == MacroKind.HOST) "h:${button.hostAction}" else "i:$index"

    /** This device's id as the PC writes it in a button's `devices` list. */
    private val deviceId: String by lazy {
        try {
            DeviceProtocol.hex(com.supermarsx.uberdisplay.sync.DeviceSync.deviceId())
        } catch (_: RuntimeException) {
            ""
        }
    }

    private val contentPad: Float get() = (if (panel) 8f else 6f) * density
    private var dotsHeight = 0f

    private fun relayout() {
        lines.clear()
        if (width <= 0 || height <= 0) return
        // A button the PC meant for other devices is not laid out here; it stays in the pad.
        val items = buttons.mapIndexedNotNull { index, b ->
            if (b.shownOn(deviceId)) MacroGrid.Item(index, b.w, b.h, b.page, b.group) else null
        }
        fun layout(reserve: Float) = MacroGrid.layout(
            items,
            MacroGrid.Config(
                width = width - 2 * contentPad,
                height = height - 2 * contentPad - reserve,
                columns = settings.columns,
                rows = settings.rows,
                tile = settings.tileDp * density,
                gap = settings.gapDp * density,
                header = 26f * density * settings.labelScale.coerceIn(0.8f, 1.4f),
                overflow = if (settings.paged) MacroGrid.Overflow.PAGED else MacroGrid.Overflow.SCROLL
            )
        )
        var result = layout(0f)
        dotsHeight = 0f
        // The page indicator takes room only when there is more than one screen to show.
        if (settings.pageDots && (result.screens.size > 1 || result.screens[0].title.isNotEmpty())) {
            dotsHeight = 22f * density
            result = layout(dotsHeight)
            if (result.screens.size == 1 && result.screens[0].title.isEmpty()) dotsHeight = 0f
        }
        grid = result
        screen = screen.coerceIn(0, grid.screens.size - 1)
        scrollY = scrollY.coerceIn(0f, maxScroll())
        invalidate()
    }

    private fun viewport(): Float = height - 2 * contentPad - dotsHeight

    private fun maxScroll(): Float =
        max(0f, (grid.screens.getOrNull(screen)?.contentHeight ?: 0f) - viewport())

    override fun onSizeChanged(w: Int, h: Int, oldw: Int, oldh: Int) {
        super.onSizeChanged(w, h, oldw, oldh)
        relayout()
    }

    // endregion

    // region link

    private val resultListener: (Packet.HostActionResult) -> Unit = { result ->
        handler.post { onResult(result) }
    }

    private val linkWatch = object : Runnable {
        override fun run() {
            refreshLink()
            handler.postDelayed(this, 500)
        }
    }

    /** Looks at the connection again: a host action tile is usable only on a PC that runs them. */
    fun refreshLink() {
        val nowLinked = TransportStatus.tcpActive
        val nowGate = HostActions.gate()
        if (linked && !nowLinked) {
            // The host has already let go of everything; no answer can come.
            tracker.reset()
            feedback.linkLost()
            handler.removeCallbacks(trackerRun)
        }
        if (nowLinked != linked || nowGate != gate) {
            linked = nowLinked
            gate = nowGate
            invalidate()
        }
    }

    override fun onAttachedToWindow() {
        super.onAttachedToWindow()
        HostActions.addListener(resultListener)
        linked = TransportStatus.tcpActive
        gate = HostActions.gate()
        handler.postDelayed(linkWatch, 500)
    }

    override fun onDetachedFromWindow() {
        super.onDetachedFromWindow()
        HostActions.removeListener(resultListener)
        handler.removeCallbacks(linkWatch)
        releaseAll()
    }

    /** Lets go of everything held; call when the screen stops or the pad is hidden. */
    fun releaseAll() {
        cancelTouches()
        for (packet in tracker.releaseAll()) HostActions.send(packet)
    }

    private val trackerRun = Runnable { pollTracker() }

    private fun scheduleTracker() {
        handler.removeCallbacks(trackerRun)
        val next = tracker.nextDue() ?: return
        handler.postDelayed(trackerRun, max(0L, next - SystemClock.uptimeMillis()))
    }

    private fun pollTracker() {
        val now = SystemClock.uptimeMillis()
        for (due in tracker.poll(now)) {
            when (due) {
                is HostActionTracker.Due.Repeat -> {
                    HostActions.send(due.packet)
                    feedback.repeat("h:${due.packet.id}", now)
                    cue(Cue.REPEAT)
                }
                is HostActionTracker.Due.TimedOut -> {
                    feedback.timeout("h:${due.id}")
                    historyIds.remove(due.id)?.let { MacroHistory.shared.update(it, MacroResult.NO_ANSWER) }
                }
            }
        }
        scheduleTracker()
        invalidate()
    }

    private fun onResult(result: Packet.HostActionResult) {
        // The PC may ask for another page of its buttons, with an answer or by itself.
        if (result.page.isNotEmpty()) showPage(result.page)
        val flash = tracker.result(result) ?: return
        val now = SystemClock.uptimeMillis()
        val outcome = MacroResult.of(flash.outcome)
        feedback.result("h:${flash.id}", outcome, flash.message, flash.state, now)
        historyIds.remove(flash.id)?.let { MacroHistory.shared.update(it, outcome, flash.message) }
        if (outcome.isFailure) {
            if (settings.bannerSeconds > 0) {
                val label = buttons.firstOrNull { it.hostAction == flash.id }?.label.orEmpty()
                val text = flash.message.ifEmpty { resultText(outcome) }
                banner = if (label.isEmpty()) text else context.getString(R.string.macro_banner, label, text)
                bannerUntil = now + settings.bannerSeconds * 1000L
            }
            cue(Cue.FAILURE)
        } else if (outcome == MacroResult.OK) {
            cue(Cue.SUCCESS)
        }
        scheduleTracker()
        invalidate()
    }

    /** The few words for an outcome. */
    fun resultText(result: MacroResult): String = context.getString(
        when (result) {
            MacroResult.SENT -> R.string.macro_result_sent
            MacroResult.WAITING -> R.string.macro_result_waiting
            MacroResult.OK -> R.string.macro_result_ok
            MacroResult.FAILED -> R.string.macro_result_failed
            MacroResult.NOT_ALLOWED -> R.string.macro_result_not_allowed
            MacroResult.UNKNOWN_ID -> R.string.macro_result_unknown
            MacroResult.BUSY -> R.string.macro_result_busy
            MacroResult.NO_ANSWER -> R.string.macro_result_no_answer
            MacroResult.NOT_CONNECTED -> R.string.macro_result_not_connected
            MacroResult.NEEDS_HOST -> R.string.macro_needs_host
            MacroResult.INVALID -> R.string.macro_result_invalid
        }
    )

    // endregion

    // region feedback cues

    private enum class Cue { PRESS, REPEAT, SUCCESS, FAILURE }

    /** Vibration and sound from the shared Keyboard feedback engine, one effect per phase. */
    private fun cue(cue: Cue) {
        when (cue) {
            Cue.PRESS -> if (settings.feedback) KeyFeedback.perform(context, FeedbackEvent.MACRO)
            Cue.REPEAT -> if (settings.feedback) KeyFeedback.perform(context, FeedbackEvent.REPEAT)
            Cue.SUCCESS -> if (settings.resultCue) KeyFeedback.perform(context, FeedbackEvent.CONTROL)
            Cue.FAILURE -> if (settings.resultCue) {
                // Two heavier pulses, so a failure is felt apart from a press.
                KeyFeedback.perform(context, FeedbackEvent.MACRO, KeyClass.SPACE_ENTER)
                handler.postDelayed(
                    { KeyFeedback.perform(context, FeedbackEvent.MACRO, KeyClass.SPACE_ENTER) }, 130
                )
            }
        }
    }

    // endregion

    // region actions

    private fun record(button: MacroButton, result: MacroResult, message: String = ""): Long =
        MacroHistory.shared.add(System.currentTimeMillis(), button.label.ifEmpty { subText(button) }, result, message)

    /** Why a host action tile cannot be pressed now, or null when it can. */
    private fun blocked(button: MacroButton): MacroResult? = when {
        button.kind != MacroKind.HOST -> null
        !DeviceProtocol.isActionId(button.hostAction) -> MacroResult.INVALID
        gate == HostActionTracker.Gate.READY -> null
        gate == HostActionTracker.Gate.NOT_CONNECTED -> MacroResult.NOT_CONNECTED
        else -> MacroResult.NEEDS_HOST
    }

    /** Sends what the tile stands for (anything but a host action). True when something went out. */
    private fun activate(index: Int, button: MacroButton, quiet: Boolean = false): Boolean {
        val key = keyOf(index, button)
        val now = SystemClock.uptimeMillis()
        val result: MacroResult = when (button.kind) {
            MacroKind.KEYS -> when {
                Macro.parse(button.keys).isNullOrEmpty() -> MacroResult.INVALID
                Macro.run(button.keys) -> MacroResult.SENT
                else -> MacroResult.NOT_CONNECTED
            }
            MacroKind.TEXT -> typeText(button.text)
            MacroKind.LOCAL -> if (local(button.local)) MacroResult.SENT else MacroResult.INVALID
            MacroKind.HOST -> return false
        }
        if (!quiet) record(button, result)
        if (result == MacroResult.SENT) {
            feedback.sent(key, now, awaiting = false)
            invalidate()
            return true
        }
        if (!quiet) {
            host?.notice(
                when {
                    result == MacroResult.NOT_CONNECTED -> context.getString(R.string.keyboard_not_connected)
                    button.kind == MacroKind.LOCAL -> context.getString(R.string.macro_local_unavailable)
                    else -> context.getString(R.string.macro_keys_invalid)
                }
            )
        }
        return false
    }

    private fun typeText(text: String): MacroResult {
        if (!TransportStatus.tcpActive) return MacroResult.NOT_CONNECTED
        if (RemoteText.acceptsText()) {
            // The PC types the characters as they are, whatever its keyboard layout.
            for (piece in MacroText.chunks(text, DeviceProtocol.TEXT_INPUT_MAX_BYTES)) RemoteText.sendText(piece)
            return MacroResult.SENT
        }
        val plan = MacroText.plan(text)
        if (plan.untyped.isNotEmpty()) {
            host?.notice(context.getString(R.string.macro_text_untyped, plan.untyped.take(24)))
        }
        return if (Macro.runSteps(plan.steps)) MacroResult.SENT else MacroResult.INVALID
    }

    private fun local(action: String): Boolean {
        MacroLocal.pageOf(action)?.let { return showPage(it) }
        return when (action) {
            MacroLocal.PAGE_NEXT -> {
                showScreen(screen + 1)
                true
            }
            MacroLocal.PAGE_PREVIOUS -> {
                showScreen(screen - 1)
                true
            }
            MacroLocal.PAGE_FIRST -> {
                showScreen(0)
                true
            }
            else -> host?.localAction(action) == true
        }
    }

    // endregion

    // region touch

    private class Touch(val pointer: Int, val cell: MacroGrid.Cell, val x: Float, val y: Float) {
        /** The press was taken: the finger rested, or came up without moving. */
        var committed = false

        /** A host press went out and its release is owed. */
        var hostPressed = false

        /** The tile already did its thing (a repeat fired, a long press was used). */
        var consumed = false
        val token = Any()
    }

    private val touches = HashMap<Int, Touch>()

    private enum class Gesture { NONE, SCROLL, SWIPE }

    private var gesture = Gesture.NONE
    private var gesturePointer = -1
    private var lastY = 0f
    private var downX = 0f

    private class Drag(val index: Int, val cell: MacroGrid.Cell) {
        var x = 0f
        var y = 0f
        var target = -1
    }

    private var drag: Drag? = null
    private var edgeFlipAt = 0L

    private fun contentX(x: Float) = x - contentPad

    private fun contentY(y: Float) = y - contentPad + scrollY

    private fun cellAt(x: Float, y: Float): MacroGrid.Cell? {
        if (y < contentPad || y > contentPad + viewport()) return null
        val cx = contentX(x)
        val cy = contentY(y)
        return grid.screens.getOrNull(screen)?.cells?.firstOrNull { it.rect.contains(cx, cy) }
    }

    private fun button(cell: MacroGrid.Cell): MacroButton? = buttons.getOrNull(cell.index)

    @SuppressLint("ClickableViewAccessibility")
    override fun onTouchEvent(event: MotionEvent): Boolean {
        val action = event.actionMasked
        if (action == MotionEvent.ACTION_DOWN) {
            velocity?.recycle()
            velocity = VelocityTracker.obtain()
            scroller.forceFinished(true)
            gesture = Gesture.NONE
            gesturePointer = event.getPointerId(0)
            lastY = event.y
            downX = event.x
            parent?.requestDisallowInterceptTouchEvent(true)
        }
        velocity?.addMovement(event)
        when (action) {
            MotionEvent.ACTION_DOWN, MotionEvent.ACTION_POINTER_DOWN -> {
                val index = event.actionIndex
                onDown(event.getPointerId(index), event.getX(index), event.getY(index))
            }
            MotionEvent.ACTION_MOVE -> onMove(event)
            MotionEvent.ACTION_UP, MotionEvent.ACTION_POINTER_UP -> {
                val index = event.actionIndex
                onUp(event.getPointerId(index), event.getX(index), event.getY(index))
                if (action == MotionEvent.ACTION_UP) endGesture()
            }
            MotionEvent.ACTION_CANCEL -> {
                cancelTouches()
                gesture = Gesture.NONE
            }
        }
        return true
    }

    private fun onDown(pointer: Int, x: Float, y: Float) {
        if (gesture != Gesture.NONE || drag != null) return
        // The banner lies over the top row; a tap on it is for the banner.
        if (banner != null && y < contentPad + 34f * density) return
        val cell = cellAt(x, y) ?: return
        val touch = Touch(pointer, cell, x, y)
        touches[pointer] = touch
        if (editing) {
            handler.postAtTime({ startDrag(touch) }, touch.token, SystemClock.uptimeMillis() + DRAG_MS)
        } else {
            val item = button(cell) ?: return
            // Shown at once; what is sent waits until the finger has proved it is a press.
            feedback.down(keyOf(cell.index, item))
            handler.postAtTime({ commit(touch) }, touch.token, SystemClock.uptimeMillis() + COMMIT_MS)
            handler.postAtTime({ longPress(touch) }, touch.token, SystemClock.uptimeMillis() + LONG_MS)
        }
        invalidate()
    }

    /** The finger has rested on the tile: its press counts from here. */
    private fun commit(touch: Touch) {
        if (touch.committed || touches[touch.pointer] !== touch) return
        touch.committed = true
        val item = button(touch.cell) ?: return
        val key = keyOf(touch.cell.index, item)
        val now = SystemClock.uptimeMillis()
        if (item.kind == MacroKind.HOST) {
            val why = blocked(item)
            if (why != null) return
            // Only a button made to repeat does: what it runs on the PC is not known here.
            val repeat = item.repeat || item.repeatMs > 0
            val packet = tracker.press(item.hostAction, repeat, now, gate, item.repeatMs) ?: return
            HostActions.send(packet)
            touch.hostPressed = true
            feedback.sent(key, now, awaiting = true)
            historyIds[item.hostAction] = record(item, MacroResult.WAITING)
            cue(Cue.PRESS)
            scheduleTracker()
        } else if (repeats(item)) {
            // Like a key: once now, then again and again while it is held.
            touch.consumed = true
            cue(Cue.PRESS)
            if (activate(touch.cell.index, item)) {
                handler.postAtTime({ repeat(touch) }, touch.token, now + settings.repeatDelayMs)
            }
        }
        invalidate()
    }

    private fun repeats(item: MacroButton): Boolean = item.kind == MacroKind.KEYS &&
        (item.repeat || settings.longPress == MacroPadSettings.LONG_REPEAT)

    private fun repeat(touch: Touch) {
        if (touches[touch.pointer] !== touch) return
        val item = button(touch.cell) ?: return
        val now = SystemClock.uptimeMillis()
        // A shortcut still being played is not queued a second time.
        if (!Macro.busy && activate(touch.cell.index, item, quiet = true)) {
            feedback.repeat(keyOf(touch.cell.index, item), now)
            cue(Cue.REPEAT)
        }
        handler.postAtTime({ repeat(touch) }, touch.token, now + settings.repeatIntervalMs)
        invalidate()
    }

    private fun longPress(touch: Touch) {
        if (touches[touch.pointer] !== touch || touch.consumed || touch.hostPressed) return
        if (settings.longPress != MacroPadSettings.LONG_EDIT || !canEdit) return
        touch.consumed = true
        val item = button(touch.cell) ?: return
        feedback.up(keyOf(touch.cell.index, item))
        if (settings.locked) {
            host?.notice(context.getString(R.string.macro_locked))
        } else {
            host?.editTile(touch.cell.index)
        }
        invalidate()
    }

    private fun onMove(event: MotionEvent) {
        val active = drag
        if (active != null) {
            val index = event.findPointerIndex(gesturePointer).takeIf { it >= 0 } ?: 0
            moveDrag(active, event.getX(index), event.getY(index))
            return
        }
        val index = event.findPointerIndex(gesturePointer)
        if (index < 0) return
        val x = event.getX(index)
        val y = event.getY(index)
        if (gesture == Gesture.NONE) {
            val touch = touches[gesturePointer]
            // A press that was taken stays a press, wherever the finger goes.
            if (touch != null && touch.committed) return
            val dx = x - (touch?.x ?: downX)
            val dy = y - (touch?.y ?: lastY)
            if (touch == null && abs(x - downX) < touchSlop && abs(dy) < touchSlop) return
            if (abs(dx) < touchSlop && abs(dy) < touchSlop) return
            // The finger moved before it pressed: this is a scroll or a page turn.
            if (touch != null) drop(touch)
            gesture = if (abs(dx) > abs(dy)) Gesture.SWIPE else Gesture.SCROLL
            lastY = y
        }
        if (gesture == Gesture.SCROLL) {
            scrollY = (scrollY - (y - lastY)).coerceIn(0f, maxScroll())
            lastY = y
            invalidate()
        }
    }

    private fun onUp(pointer: Int, x: Float, y: Float) {
        val active = drag
        if (active != null) {
            if (pointer == gesturePointer) endDrag(active)
            return
        }
        val touch = touches[pointer]
        if (touch != null) {
            handler.removeCallbacksAndMessages(touch.token)
            if (editing) {
                touches.remove(pointer)
                host?.editTile(touch.cell.index)
            } else {
                // Still in the map while it is finished, so a tap that never rested commits now.
                finish(touch)
                touches.remove(pointer)
                handler.removeCallbacksAndMessages(touch.token)
            }
        } else if (gesture == Gesture.NONE && pointer == gesturePointer && !tapChrome(x, y) && editing) {
            emptyCellAt(x, y)?.let { host?.addTile(currentPage(), it) }
        }
        invalidate()
    }

    /** The finger came up from a tile it was pressing. */
    private fun finish(touch: Touch) {
        val item = button(touch.cell) ?: return
        val key = keyOf(touch.cell.index, item)
        feedback.up(key)
        if (!touch.committed) commit(touch)
        if (item.kind == MacroKind.HOST) {
            if (touch.hostPressed) {
                tracker.release(item.hostAction)?.let { HostActions.send(it) }
                scheduleTracker()
                return
            }
            // A tile that cannot be pressed says why.
            val why = blocked(item) ?: return
            record(item, why)
            host?.notice(resultText(why))
            return
        }
        if (touch.consumed) return
        cue(Cue.PRESS)
        activate(touch.cell.index, item)
    }

    /** Forgets a touch that turned out not to be a press. Nothing was sent for it. */
    private fun drop(touch: Touch) {
        touches.remove(touch.pointer)
        handler.removeCallbacksAndMessages(touch.token)
        button(touch.cell)?.let { feedback.up(keyOf(touch.cell.index, it)) }
        invalidate()
    }

    private fun endGesture() {
        if (gesture == Gesture.SWIPE) {
            velocity?.computeCurrentVelocity(1000)
            val vx = velocity?.xVelocity ?: 0f
            if (abs(vx) > 200 * density && grid.screens.size > 1) {
                // No wrapping on a swipe: the first and last screens are ends.
                val next = (screen + if (vx < 0) 1 else -1).coerceIn(0, grid.screens.size - 1)
                if (next != screen) showScreen(next)
            }
        } else if (gesture == Gesture.SCROLL && maxScroll() > 0f) {
            velocity?.computeCurrentVelocity(1000)
            val vy = velocity?.yVelocity ?: 0f
            scroller.fling(0, scrollY.toInt(), 0, -vy.toInt(), 0, 0, 0, maxScroll().toInt())
            postInvalidateOnAnimation()
        }
        gesture = Gesture.NONE
        velocity?.recycle()
        velocity = null
    }

    /** A tap on the banner or on the page indicator. True when it was one. */
    private fun tapChrome(x: Float, y: Float): Boolean {
        if (banner != null && y < contentPad + 34f * density) {
            host?.showHistory()
            return true
        }
        if (dotsHeight > 0f && y > height - contentPad - dotsHeight && grid.screens.size > 1) {
            showScreen(if (x < width / 2f) screen - 1 else screen + 1)
            return true
        }
        return false
    }

    /** The group of the empty cell at ([x], [y]), or null when there is none there. */
    private fun emptyCellAt(x: Float, y: Float): String? {
        val current = grid.screens.getOrNull(screen) ?: return null
        val cx = contentX(x)
        val cy = contentY(y)
        val hole = current.empty.firstOrNull { it.contains(cx, cy) } ?: return null
        // The group of the tile nearest above or beside it.
        val near = current.cells.filter { it.rect.top <= hole.top + 1f }.maxByOrNull { it.rect.top * 10000f + it.rect.left }
        return near?.let { button(it)?.group }.orEmpty()
    }

    private fun cancelTouches() {
        for (touch in touches.values.toList()) {
            handler.removeCallbacksAndMessages(touch.token)
            val item = button(touch.cell) ?: continue
            feedback.up(keyOf(touch.cell.index, item))
            if (touch.hostPressed) tracker.release(item.hostAction)?.let { HostActions.send(it) }
        }
        touches.clear()
        drag = null
    }

    // endregion

    // region reordering

    private fun startDrag(touch: Touch) {
        if (touches[touch.pointer] !== touch || !editing) return
        val item = button(touch.cell) ?: return
        touches.remove(touch.pointer)
        if (item.isManaged) {
            host?.notice(context.getString(R.string.macro_managed_by, host?.managedBy().orEmpty()))
            return
        }
        performHapticFeedback(android.view.HapticFeedbackConstants.LONG_PRESS)
        gesturePointer = touch.pointer
        drag = Drag(touch.cell.index, touch.cell).also {
            it.x = touch.x
            it.y = touch.y
        }
        invalidate()
    }

    private fun moveDrag(active: Drag, x: Float, y: Float) {
        active.x = x
        active.y = y
        active.target = cellAt(x, y)?.index ?: -1
        // Held at the left or right edge: turn to the neighbouring screen.
        val edge = 28f * density
        val now = SystemClock.uptimeMillis()
        if ((x < edge || x > width - edge) && grid.screens.size > 1) {
            if (edgeFlipAt == 0L) edgeFlipAt = now + 700
            if (now >= edgeFlipAt) {
                val next = (screen + if (x < edge) -1 else 1).coerceIn(0, grid.screens.size - 1)
                if (next != screen) showScreen(next)
                edgeFlipAt = now + 900
            }
            postInvalidateDelayed(100)
        } else {
            edgeFlipAt = 0L
        }
        invalidate()
    }

    private fun endDrag(active: Drag) {
        drag = null
        edgeFlipAt = 0L
        if (active.target >= 0 && active.target != active.index) host?.moveTile(active.index, active.target)
        invalidate()
    }

    // endregion

    // region drawing

    override fun computeScroll() {
        if (scroller.computeScrollOffset()) {
            scrollY = scroller.currY.toFloat().coerceIn(0f, maxScroll())
            postInvalidateOnAnimation()
        }
    }

    private val lines = HashMap<String, Fitted>()

    /** A label made to fit: its text size and one or two lines. */
    private class Fitted(val size: Float, val lines: List<String>)

    /**
     * Fits [text] into [width]: on one line, smaller if it must be; then on two lines, again
     * smaller if it must be; and only a text no size holds ends in an ellipsis.
     */
    private fun fit(text: String, paint: TextPaint, width: Float, size: Float, maxLines: Int): Fitted {
        val key = "$text|${width.toInt()}|${size.toInt()}|$maxLines"
        lines[key]?.let { return it }
        var result: Fitted? = null
        val steps = floatArrayOf(1f, 0.92f, 0.84f, 0.76f)
        for (step in steps) {
            paint.textSize = size * step
            if (paint.measureText(text) <= width) {
                result = Fitted(size * step, listOf(text))
                break
            }
        }
        if (result == null && maxLines > 1) {
            for (step in floatArrayOf(0.92f, 0.84f, 0.76f, 0.68f)) {
                paint.textSize = size * step
                val broken = breakInTwo(text, paint, width) ?: continue
                result = Fitted(size * step, broken)
                break
            }
        }
        if (result == null) {
            val smallest = size * (if (maxLines > 1) 0.68f else 0.76f)
            paint.textSize = smallest
            val out = ArrayList<String>()
            var rest = text
            if (maxLines > 1) {
                val count = paint.breakText(rest, true, width, null).coerceAtLeast(1)
                val cut = rest.lastIndexOf(' ', count).takeIf { it > 0 } ?: count
                out.add(rest.substring(0, cut).trim())
                rest = rest.substring(cut).trim()
            }
            out.add(TextUtils.ellipsize(rest, paint, width, TextUtils.TruncateAt.END).toString())
            result = Fitted(smallest, out)
        }
        if (lines.size > 400) lines.clear()
        lines[key] = result
        return result
    }

    /** [text] on two lines that both fit [width], broken at the space nearest the middle. */
    private fun breakInTwo(text: String, paint: TextPaint, width: Float): List<String>? {
        var best: List<String>? = null
        var bestSpread = Float.MAX_VALUE
        var at = text.indexOf(' ')
        while (at > 0) {
            val first = text.substring(0, at)
            val second = text.substring(at + 1)
            val a = paint.measureText(first)
            val b = paint.measureText(second)
            if (a <= width && b <= width && abs(a - b) < bestSpread) {
                best = listOf(first, second)
                bestSpread = abs(a - b)
            }
            at = text.indexOf(' ', at + 1)
        }
        return best
    }

    /** What the tile does, in a few words, for its second line. */
    private fun subText(button: MacroButton): String = when {
        button.sub.isNotEmpty() -> button.sub
        button.kind == MacroKind.KEYS -> button.keys
        button.kind == MacroKind.TEXT -> context.getString(R.string.macro_sub_text)
        button.kind == MacroKind.HOST -> context.getString(R.string.macro_sub_host)
        else -> localName(context, button.local)
    }

    override fun onDraw(canvas: Canvas) {
        super.onDraw(canvas)
        val now = SystemClock.uptimeMillis()
        if (panel) {
            rect.set(0f, 0f, width.toFloat(), height.toFloat())
            fill.color = colorScrim
            canvas.drawRoundRect(rect, 10f * density, 10f * density, fill)
        }
        val current = grid.screens.getOrNull(screen) ?: return
        val pad = contentPad
        canvas.save()
        canvas.clipRect(0f, pad - 2f * density, width.toFloat(), pad + viewport() + 2f * density)
        canvas.translate(pad, pad - scrollY)

        for (heading in current.headings) drawHeading(canvas, heading)
        if (editing) for (hole in current.empty) drawEmpty(canvas, hole)
        val dragged = drag
        for (cell in current.cells) {
            val item = buttons.getOrNull(cell.index) ?: continue
            if (dragged != null && dragged.index == cell.index) {
                drawTile(canvas, cell.rect, item, cell.index, now, ghost = true)
            } else {
                drawTile(canvas, cell.rect, item, cell.index, now)
            }
            if (dragged != null && dragged.target == cell.index && dragged.target != dragged.index) {
                rect.set(cell.rect.left, cell.rect.top, cell.rect.right, cell.rect.bottom)
                stroke.color = colorGold
                stroke.strokeWidth = 3f * density
                canvas.drawRoundRect(rect, radius(cell.rect), radius(cell.rect), stroke)
            }
        }
        canvas.restore()

        if (dragged != null) {
            // The tile under the finger, a little raised.
            val item = buttons.getOrNull(dragged.index)
            if (item != null) {
                val w = dragged.cell.rect.width
                val h = dragged.cell.rect.height
                val lifted = MacroGrid.Rect(dragged.x - w / 2f, dragged.y - h / 2f, dragged.x + w / 2f, dragged.y + h / 2f)
                drawTile(canvas, lifted, item, dragged.index, now)
            }
        }
        if (buttons.isEmpty()) {
            labelPaint.textSize = 15f * scaledDensity
            labelPaint.color = colorMuted
            canvas.drawText(
                context.getString(if (canEdit) R.string.macro_empty_edit else R.string.macro_empty),
                width / 2f, height / 2f, labelPaint
            )
        }
        drawDots(canvas, current)
        drawBanner(canvas, now)

        if (feedback.animating(now) || (banner != null && now < bannerUntil)) {
            // Slowly where nothing moves; every frame while something does.
            if (reducedMotion) postInvalidateDelayed(250) else postInvalidateOnAnimation()
        }
    }

    private fun radius(r: MacroGrid.Rect): Float =
        min(settings.radiusDp * density, min(r.width, r.height) / 2f)

    private fun drawHeading(canvas: Canvas, heading: MacroGrid.Heading) {
        smallPaint.textAlign = Paint.Align.LEFT
        smallPaint.textSize = 13f * scaledDensity * settings.labelScale.coerceIn(0.8f, 1.4f)
        smallPaint.color = colorGold
        val r = heading.rect
        val baseline = r.top + r.height / 2f - (smallPaint.descent() + smallPaint.ascent()) / 2f
        val title = TextUtils.ellipsize(heading.title, smallPaint, r.width * 0.8f, TextUtils.TruncateAt.END).toString()
        canvas.drawText(title, r.left + 2f * density, baseline, smallPaint)
        val after = r.left + smallPaint.measureText(title) + 10f * density
        stroke.color = ColorUtils.setAlphaComponent(colorGold, 90)
        stroke.strokeWidth = density
        canvas.drawLine(after, r.top + r.height / 2f, r.right, r.top + r.height / 2f, stroke)
    }

    private fun drawEmpty(canvas: Canvas, hole: MacroGrid.Rect) {
        rect.set(hole.left, hole.top, hole.right, hole.bottom)
        stroke.color = ColorUtils.setAlphaComponent(colorText, 40)
        stroke.strokeWidth = density
        canvas.drawRoundRect(rect, radius(hole), radius(hole), stroke)
        iconPaint.color = ColorUtils.setAlphaComponent(colorText, 70)
        MacroIcons.draw(
            canvas, "plus", (hole.left + hole.right) / 2f, (hole.top + hole.bottom) / 2f,
            min(hole.width, hole.height) * 0.3f, iconPaint
        )
    }

    private fun drawTile(
        canvas: Canvas,
        r: MacroGrid.Rect,
        source: MacroButton,
        index: Int,
        now: Long,
        ghost: Boolean = false
    ) {
        val look = feedback.look(keyOf(index, source), now)
        // A toggle in its second state shows what the PC gave for it.
        val item = if (look.toggle == true && (source.altLabel.isNotEmpty() || source.altIcon.isNotEmpty() || source.altColor.isNotEmpty())) {
            source.copy(
                label = source.altLabel.ifEmpty { source.label },
                icon = source.altIcon.ifEmpty { source.icon },
                color = source.altColor.ifEmpty { source.color }
            )
        } else {
            source
        }
        val disabled = !editing && blocked(item) != null
        val dim = when {
            ghost -> 0.25f
            disabled -> 0.5f
            else -> 1f
        }
        fun a(alpha: Int) = (alpha * dim).toInt().coerceIn(0, 255)
        val accent = accent(item.color)
        val plain = MacroPadFormat.colorOf(item.color) == "plain"
        val radius = radius(r)

        canvas.save()
        val pressed = look.pressed && settings.pressVisual && !editing
        if (pressed && !reducedMotion) canvas.scale(0.96f, 0.96f, (r.left + r.right) / 2f, (r.top + r.bottom) / 2f)

        // A soft shadow under the tile, then the surface.
        rect.set(r.left, r.top + 1.5f * density, r.right, r.bottom + 1.5f * density)
        fill.color = ColorUtils.setAlphaComponent(0xFF000000.toInt(), a(if (panel) 70 else 45))
        if (settings.style != MacroPadSettings.STYLE_OUTLINED && settings.style != MacroPadSettings.STYLE_GLASS) {
            canvas.drawRoundRect(rect, radius, radius, fill)
        }
        rect.set(r.left, r.top, r.right, r.bottom)
        val surface: Int
        var ink = colorText
        var border = ColorUtils.setAlphaComponent(colorGold, 150)
        var borderWidth = density
        when (settings.style) {
            MacroPadSettings.STYLE_FILLED -> {
                surface = if (plain) colorSurface else accent
                if (!plain) {
                    // Light or dark text, whichever reads on the fill.
                    ink = if (ColorUtils.calculateLuminance(accent) > 0.45) 0xFF14130F.toInt() else 0xFFFBF8F1.toInt()
                }
            }
            MacroPadSettings.STYLE_TINTED -> surface = if (plain) colorSurface else ColorUtils.blendARGB(colorSurface, accent, 0.26f)
            MacroPadSettings.STYLE_OUTLINED -> {
                surface = ColorUtils.setAlphaComponent(colorSurface, 150)
                border = accent
                borderWidth = 1.5f * density
            }
            MacroPadSettings.STYLE_GLASS -> {
                surface = ColorUtils.setAlphaComponent(ColorUtils.blendARGB(colorSurface, accent, if (plain) 0f else 0.3f), 120)
                border = ColorUtils.setAlphaComponent(colorText, 60)
            }
            else -> surface = colorSurface
        }
        fill.color = ColorUtils.setAlphaComponent(surface, a(if (android.graphics.Color.alpha(surface) < 255) android.graphics.Color.alpha(surface) else 244))
        canvas.drawRoundRect(rect, radius, radius, fill)

        // The colour as a stripe along the leading edge.
        if (settings.style == MacroPadSettings.STYLE_STRIPE && !plain) {
            clip.reset()
            clip.addRoundRect(rect, radius, radius, Path.Direction.CW)
            canvas.save()
            canvas.clipPath(clip)
            fill.color = ColorUtils.setAlphaComponent(accent, a(255))
            canvas.drawRect(r.left, r.top, r.left + 4f * density, r.bottom, fill)
            canvas.restore()
        }
        // A fine inner highlight along the top, and the hairline border.
        rect.inset(density, density)
        stroke.strokeWidth = density
        stroke.color = ColorUtils.setAlphaComponent(colorText, a(16))
        canvas.drawRoundRect(rect, max(0f, radius - density), max(0f, radius - density), stroke)
        rect.set(r.left, r.top, r.right, r.bottom)
        stroke.color = ColorUtils.setAlphaComponent(border, a(android.graphics.Color.alpha(border)))
        stroke.strokeWidth = borderWidth
        canvas.drawRoundRect(rect, radius, radius, stroke)

        if (pressed) {
            fill.color = ColorUtils.setAlphaComponent(colorGold, 46)
            canvas.drawRoundRect(rect, radius, radius, fill)
        }

        drawContent(canvas, r, item, look, ink, accent, plain, disabled, ::a)
        drawState(canvas, r, radius, look, ink, now)
        if (settings.showBadges || item.isManaged || editing) drawBadge(canvas, r, item, ink, ::a)
        canvas.restore()
    }

    private fun drawContent(
        canvas: Canvas,
        r: MacroGrid.Rect,
        item: MacroButton,
        look: MacroTileFeedback.Look,
        ink: Int,
        accent: Int,
        plain: Boolean,
        disabled: Boolean,
        a: (Int) -> Int
    ) {
        val inset = max(6f * density, min(r.width, r.height) * 0.08f)
        val left = r.left + inset + if (settings.style == MacroPadSettings.STYLE_STRIPE && !plain) 3f * density else 0f
        val right = r.right - inset
        val top = r.top + inset
        val bottom = r.bottom - inset
        val w = right - left
        val h = bottom - top
        if (w <= 0f || h <= 0f) return

        val hasIcon = settings.showIcons && item.icon.isNotEmpty()
        // A tile with neither a label to show nor an icon still shows its label.
        val label = if (settings.showLabels || !hasIcon) item.label else ""

        // The second line: a failure and its message first, then what the tile does.
        var sub = ""
        var subColor = ColorUtils.setAlphaComponent(ink, a(175))
        when {
            editing && item.isManaged ->
                sub = context.getString(R.string.macro_managed_by, host?.managedBy().orEmpty())
            look.phase == TilePhase.FAILED && settings.resultVisual -> {
                sub = look.message.ifEmpty { resultText(look.result ?: MacroResult.FAILED) }
                subColor = colorDanger
            }
            look.phase == TilePhase.BUSY && settings.resultVisual -> sub = resultText(MacroResult.BUSY)
            disabled -> sub = resultText(blocked(item) ?: MacroResult.NEEDS_HOST)
            settings.showSub && settings.showLabels -> sub = subText(item).takeIf { it != label }.orEmpty()
        }

        val base = (min(h * 0.24f, w * 0.16f)).coerceIn(11f * scaledDensity, 19f * scaledDensity) * settings.labelScale
        val subSize = (base * 0.72f).coerceAtLeast(9f * scaledDensity)
        // Beside the label on a wide, low tile; above it otherwise.
        val beside = hasIcon && label.isNotEmpty() && (w > h * 2.1f || h < 54f * density)
        var iconSize = if (!hasIcon) 0f else when {
            beside -> min(h * 0.62f, w * 0.26f)
            label.isEmpty() && sub.isEmpty() -> min(w, h) * 0.56f
            else -> min(h * 0.4f, w * 0.5f)
        } * settings.iconScale
        iconSize = iconSize.coerceAtMost(min(w, h) * 0.9f)

        val textLeft = if (beside) left + iconSize + 8f * density else left
        val textWidth = right - textLeft
        var fitted: Fitted? = null
        if (label.isNotEmpty() && textWidth > 8f * density) {
            fitted = fit(label, labelPaint, textWidth, base, 2)
        }
        var subLines: Fitted? = null
        if (sub.isNotEmpty() && textWidth > 8f * density) {
            subLines = fit(sub, subPaint, textWidth, subSize, if (disabled || look.phase == TilePhase.FAILED) 2 else 1)
        }
        fun height(f: Fitted?) = if (f == null) 0f else f.lines.size * f.size * 1.18f
        var textHeight = height(fitted) + height(subLines) + if (fitted != null && subLines != null) 2f * density else 0f
        val stackGap = if (hasIcon && !beside && textHeight > 0f) 4f * density else 0f
        // What does not fit goes: first the second line, then the icon shrinks.
        var total = (if (beside) 0f else iconSize + stackGap) + textHeight
        if (total > h && subLines != null && !disabled && look.phase != TilePhase.FAILED) {
            subLines = null
            textHeight = height(fitted)
            total = (if (beside) 0f else iconSize + stackGap) + textHeight
        }
        if (total > h && hasIcon && !beside) {
            iconSize = max(0f, h - textHeight - stackGap)
            total = iconSize + stackGap + textHeight
        }

        val iconColor = when {
            settings.style == MacroPadSettings.STYLE_FILLED -> ink
            plain -> colorGold
            else -> ColorUtils.blendARGB(accent, ink, 0.25f)
        }
        var y = top + (h - min(total, h)) / 2f
        if (hasIcon && iconSize > 4f * density) {
            iconPaint.color = ColorUtils.setAlphaComponent(iconColor, a(255))
            if (beside) {
                MacroIcons.draw(canvas, item.icon, left + iconSize / 2f, (top + bottom) / 2f, iconSize, iconPaint)
            } else {
                MacroIcons.draw(canvas, item.icon, (left + right) / 2f, y + iconSize / 2f, iconSize, iconPaint)
                y += iconSize + stackGap
            }
        }
        if (beside) y = top + (h - min(textHeight, h)) / 2f
        val centre = textLeft + textWidth / 2f
        fun text(f: Fitted?, paint: TextPaint, color: Int) {
            if (f == null) return
            paint.textSize = f.size
            paint.color = color
            for (line in f.lines) {
                y += f.size * 1.18f
                if (y - f.size * 0.2f > bottom + 1f) return
                canvas.drawText(line, centre, y - f.size * 0.28f, paint)
            }
        }
        text(fitted, labelPaint, ColorUtils.setAlphaComponent(ink, a(255)))
        if (fitted != null && subLines != null) y += 2f * density
        text(subLines, subPaint, subColor)
    }

    /** The marks of a press on top of the tile: sent, running, the result, a repeat's pulse. */
    private fun drawState(canvas: Canvas, r: MacroGrid.Rect, radius: Float, look: MacroTileFeedback.Look, ink: Int, now: Long) {
        rect.set(r.left, r.top, r.right, r.bottom)
        // A toggle's state stays on the tile: a filled or an empty bar along the foot.
        val toggle = look.toggle
        if (toggle != null) {
            val barW = min(r.width * 0.36f, 44f * density)
            val barY = r.bottom - 6f * density
            val cx = (r.left + r.right) / 2f
            stroke.strokeWidth = 3f * density
            stroke.strokeCap = Paint.Cap.ROUND
            stroke.color = if (toggle) colorGold else ColorUtils.setAlphaComponent(ink, 70)
            canvas.drawLine(cx - barW / 2f, barY, cx + barW / 2f, barY, stroke)
            stroke.strokeCap = Paint.Cap.BUTT
            if (toggle) {
                stroke.strokeWidth = 2f * density
                canvas.drawRoundRect(rect, radius, radius, stroke)
            }
        }
        val pulse = look.pulse
        if (pulse != null && settings.pressVisual) {
            // Each repeat: a ring that widens and fades (or simply a brighter border).
            val grow = if (reducedMotion) 0f else pulse * 5f * density
            rect.inset(-grow, -grow)
            stroke.strokeWidth = 2f * density
            stroke.color = ColorUtils.setAlphaComponent(colorGold, ((1f - pulse) * 220).toInt().coerceIn(0, 255))
            canvas.drawRoundRect(rect, radius + grow, radius + grow, stroke)
            rect.set(r.left, r.top, r.right, r.bottom)
        }
        val ring = min(9f * density, min(r.width, r.height) * 0.16f)
        val ringX = r.right - ring - 6f * density
        val ringY = r.bottom - ring - 6f * density
        when (look.phase) {
            TilePhase.SENT -> if (settings.pressVisual) {
                stroke.strokeWidth = 2f * density
                stroke.color = ColorUtils.setAlphaComponent(colorGold, ((1f - look.progress) * 255).toInt().coerceIn(0, 255))
                canvas.drawRoundRect(rect, radius, radius, stroke)
            }
            TilePhase.RUNNING -> if (settings.progress) {
                stroke.strokeWidth = 2f * density
                stroke.strokeCap = Paint.Cap.ROUND
                stroke.color = ColorUtils.setAlphaComponent(colorGold, 70)
                canvas.drawCircle(ringX, ringY, ring, stroke)
                stroke.color = colorGold
                rect.set(ringX - ring, ringY - ring, ringX + ring, ringY + ring)
                // A quarter of the ring going round; still when motion is reduced.
                val start = if (reducedMotion) -90f else (now % 900L) / 900f * 360f
                canvas.drawArc(rect, start, 100f, false, stroke)
                stroke.strokeCap = Paint.Cap.BUTT
                look.elapsedSeconds?.let { seconds ->
                    smallPaint.textAlign = Paint.Align.RIGHT
                    smallPaint.textSize = 10.5f * scaledDensity
                    smallPaint.color = ColorUtils.setAlphaComponent(ink, 200)
                    canvas.drawText(
                        context.getString(R.string.macro_elapsed, seconds),
                        ringX - ring - 4f * density, ringY + 4f * density, smallPaint
                    )
                }
            }
            TilePhase.OK -> if (settings.resultVisual) {
                val alpha = ((1f - look.progress * look.progress) * 255).toInt().coerceIn(0, 255)
                stroke.strokeWidth = 2f * density
                stroke.color = ColorUtils.setAlphaComponent(colorGold, alpha)
                rect.set(r.left, r.top, r.right, r.bottom)
                canvas.drawRoundRect(rect, radius, radius, stroke)
                iconPaint.color = ColorUtils.setAlphaComponent(colorGold, alpha)
                MacroIcons.draw(canvas, "check", ringX, ringY, ring * 2.2f, iconPaint)
            }
            TilePhase.FAILED -> if (settings.resultVisual) {
                rect.set(r.left, r.top, r.right, r.bottom)
                fill.color = ColorUtils.setAlphaComponent(colorDanger, 38)
                canvas.drawRoundRect(rect, radius, radius, fill)
                stroke.strokeWidth = 2f * density
                stroke.color = colorDanger
                canvas.drawRoundRect(rect, radius, radius, stroke)
                iconPaint.color = colorDanger
                MacroIcons.draw(canvas, "close", ringX, ringY, ring * 2f, iconPaint)
            }
            TilePhase.BUSY -> if (settings.progress) {
                // The cooldown: a ring that empties.
                stroke.strokeWidth = 2f * density
                stroke.color = ColorUtils.setAlphaComponent(ink, 60)
                canvas.drawCircle(ringX, ringY, ring, stroke)
                stroke.color = colorGold
                rect.set(ringX - ring, ringY - ring, ringX + ring, ringY + ring)
                canvas.drawArc(rect, -90f, 360f * (1f - look.progress), false, stroke)
            }
            TilePhase.IDLE -> Unit
        }
    }

    /** The small mark in the top corner: what kind of tile it is, and "PC" for a managed one. */
    private fun drawBadge(canvas: Canvas, r: MacroGrid.Rect, item: MacroButton, ink: Int, a: (Int) -> Int) {
        val size = min(12f * density, min(r.width, r.height) * 0.2f)
        if (size < 6f * density) return
        var x = r.right - 6f * density - size / 2f
        val y = r.top + 6f * density + size / 2f
        val color = ColorUtils.setAlphaComponent(ink, a(150))
        smallPaint.textAlign = Paint.Align.CENTER
        smallPaint.textSize = size * 0.92f
        smallPaint.color = color
        iconPaint.color = color
        if (editing) {
            // Edit mode: a pen on what can be changed here, a lock on what is managed by the PC.
            MacroIcons.draw(canvas, if (item.isManaged) "lock" else "pen", x, y, size, iconPaint)
            x -= size + 4f * density
        }
        if (settings.showBadges) {
            val icon = when (item.badgeKind) {
                "key" -> "keyboard"
                "script" -> "script"
                "program" -> "window"
                "link" -> "globe"
                "device" -> "apps"
                else -> null
            }
            when {
                icon != null -> {
                    MacroIcons.draw(canvas, icon, x, y, size, iconPaint)
                    x -= size + 4f * density
                }
                item.badgeKind == "text" -> {
                    canvas.drawText("T", x, y + size * 0.34f, smallPaint)
                    x -= size + 4f * density
                }
            }
        }
        // A button defined on the PC always says so.
        if (item.isManaged) {
            val text = context.getString(R.string.macro_badge_pc)
            val half = smallPaint.measureText(text) / 2f
            canvas.drawText(text, x + size / 2f - half, y + size * 0.34f, smallPaint)
        }
    }

    private fun drawDots(canvas: Canvas, current: MacroGrid.Screen) {
        if (dotsHeight <= 0f) return
        val y = height - contentPad - dotsHeight / 2f
        val count = grid.screens.size
        if (count > 1) {
            val step = 12f * density
            var x = width / 2f - step * (count - 1) / 2f
            for (index in 0 until count) {
                fill.color = if (index == screen) colorGold else ColorUtils.setAlphaComponent(colorMuted, 110)
                canvas.drawCircle(x, y, if (index == screen) 3.5f * density else 2.5f * density, fill)
                x += step
            }
        }
        if (current.title.isNotEmpty()) {
            smallPaint.textAlign = Paint.Align.LEFT
            smallPaint.textSize = 12f * scaledDensity
            smallPaint.color = colorMuted
            val room = width / 2f - contentPad - 12f * density * count / 2f - 8f * density
            val title = TextUtils.ellipsize(current.title, smallPaint, max(0f, room), TextUtils.TruncateAt.END).toString()
            canvas.drawText(title, contentPad + 2f * density, y + 4f * density, smallPaint)
        }
    }

    private fun drawBanner(canvas: Canvas, now: Long) {
        val text = banner ?: return
        if (now >= bannerUntil) {
            banner = null
            return
        }
        smallPaint.textAlign = Paint.Align.LEFT
        smallPaint.textSize = 13f * scaledDensity
        val pad = 10f * density
        val shown = TextUtils.ellipsize(text, smallPaint, width - 2 * contentPad - 2 * pad, TextUtils.TruncateAt.END).toString()
        val w = smallPaint.measureText(shown) + 2 * pad
        val left = (width - w) / 2f
        rect.set(left, contentPad, left + w, contentPad + 30f * density)
        fill.color = ColorUtils.setAlphaComponent(colorSurface, 245)
        canvas.drawRoundRect(rect, 6f * density, 6f * density, fill)
        stroke.color = colorDanger
        stroke.strokeWidth = 1.5f * density
        canvas.drawRoundRect(rect, 6f * density, 6f * density, stroke)
        smallPaint.color = colorText
        canvas.drawText(shown, left + pad, rect.centerY() - (smallPaint.descent() + smallPaint.ascent()) / 2f, smallPaint)
    }

    // endregion

    companion object {
        /** A finger that rests this long on a tile presses it. */
        private const val COMMIT_MS = 90L
        private const val LONG_MS = 520L

        /** Edit mode: holding a tile this long picks it up. */
        private const val DRAG_MS = 320L

        /** The name of a local action, for the tile's second line and the editor. */
        fun localName(context: Context, action: String): String {
            MacroLocal.pageOf(action)?.let { return context.getString(R.string.macro_local_page_named, it) }
            val names = context.resources.getStringArray(R.array.macro_local_entries)
            val index = MacroLocal.ALL.indexOf(action)
            return names.getOrNull(index) ?: action
        }
    }
}
