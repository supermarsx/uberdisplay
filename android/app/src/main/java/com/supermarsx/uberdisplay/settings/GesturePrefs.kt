package com.supermarsx.uberdisplay.settings

import android.content.Context
import android.content.Intent
import android.content.SharedPreferences
import android.text.InputType
import android.widget.EditText
import android.widget.FrameLayout
import android.widget.Toast
import androidx.lifecycle.DefaultLifecycleObserver
import androidx.lifecycle.LifecycleOwner
import androidx.preference.ListPreference
import androidx.preference.Preference
import androidx.preference.PreferenceFragmentCompat
import com.google.android.material.dialog.MaterialAlertDialogBuilder
import com.supermarsx.uberdisplay.R
import com.supermarsx.uberdisplay.input.Macro
import com.supermarsx.uberdisplay.input.MacroRepository
import com.supermarsx.uberdisplay.input.gestures.Gesture
import com.supermarsx.uberdisplay.input.gestures.GestureAction
import com.supermarsx.uberdisplay.input.gestures.GestureKind
import com.supermarsx.uberdisplay.input.gestures.GestureLabels
import com.supermarsx.uberdisplay.input.gestures.GestureSettings
import com.supermarsx.uberdisplay.input.gestures.PrefsGestureReader
import com.supermarsx.uberdisplay.input.gestures.TouchMode
import com.supermarsx.uberdisplay.input.touchpad.TouchpadLink
import com.supermarsx.uberdisplay.screentest.ScreenTestActivity
import com.supermarsx.uberdisplay.screentest.ScreenTestPattern

/**
 * The Touch gestures rows of the Input settings (and the two of them in the setup guide).
 * Each gesture is one list row whose value is its action; "key combination" and "macro pad
 * button" ask for the rest and store it in the same value (`keys:Ctrl+Z`, `macro:Label`).
 * A row that does not apply in the chosen touch input mode stays on screen, disabled, with
 * the reason as its summary.
 */
object GesturePrefs {
    /**
     * The two key combinations from before gestures had actions (two- and three-finger tap)
     * become the action of their gesture. Call before the rows are created: a list row stores
     * its default as soon as it is shown, after which the old combination would be passed over.
     */
    fun migrate(prefs: SharedPreferences?) {
        prefs ?: return
        val reader = PrefsGestureReader(prefs)
        val migration = GestureSettings.migration { reader.string(it) }
        if (migration.isEmpty()) return
        val editor = prefs.edit()
        for ((key, value) in migration) editor.putString(key, value)
        editor.apply()
    }

    /** Does nothing on screens that do not hold these rows. */
    fun wire(fragment: PreferenceFragmentCompat) {
        val mode = fragment.findPreference<ListPreference>(TouchMode.KEY) ?: return
        val context = fragment.requireContext()
        val prefs = fragment.preferenceManager.sharedPreferences ?: return
        val reader = PrefsGestureReader(prefs)

        fun settings(): GestureSettings = GestureSettings.load(
            reader, hostTouchInjection = null, mouse = !TouchpadLink.known() || TouchpadLink.supported()
        )

        fragment.findPreference<Preference>("gesture_test_open")?.setOnPreferenceClickListener {
            fragment.startActivity(
                Intent(context, ScreenTestActivity::class.java)
                    .putExtra(ScreenTestActivity.EXTRA_PATTERN, ScreenTestPattern.TOUCH_GESTURES.name)
            )
            true
        }

        mode.summaryProvider = Preference.SummaryProvider<ListPreference> { pref ->
            val chosen = TouchMode.of(pref.value)
            val text = context.getString(
                when (chosen) {
                    TouchMode.DIRECT -> R.string.gesture_mode_direct_summary
                    TouchMode.POINTER -> R.string.gesture_mode_pointer_summary
                    TouchMode.AUTO -> R.string.gesture_mode_auto_summary
                }
            )
            // Pointer mode is mouse input: say so when the connected PC takes none.
            val pointer = TouchMode.effective(chosen, null) == TouchMode.POINTER
            if (pointer && !settings().bindings.mouse) {
                text + " " + context.getString(R.string.gesture_mode_no_mouse)
            } else {
                text
            }
        }

        val rows = Gesture.values().mapNotNull { gesture ->
            fragment.findPreference<ListPreference>(gesture.key)?.let { gesture to it }
        }
        if (rows.isEmpty()) return

        /** Why a gesture's action is not the device's to run in the mode in effect, or null. */
        fun blocked(current: GestureSettings, gesture: Gesture): Int? = when {
            // Three fingers either drag or swipe: the swipes are off while the drag has an action.
            gesture in Gesture.SWIPES3 && current.bindings.actionFor(Gesture.THREE_DRAG) != GestureAction.None ->
                R.string.gesture_note_three_drag
            current.effective != TouchMode.DIRECT -> null
            gesture in Gesture.ALWAYS_TOUCH -> R.string.gesture_note_touch
            gesture in Gesture.WINDOWS_NATIVE && !current.directOverride -> R.string.gesture_note_windows
            else -> null
        }

        for ((gesture, pref) in rows) {
            fill(pref, gesture)
            pref.summaryProvider = Preference.SummaryProvider<ListPreference> {
                val current = settings()
                val value = GestureSettings.actionValue(gesture) { key -> reader.string(key) }
                val label = GestureLabels.action(context, gesture, value)
                val note = blocked(current, gesture)
                    ?: if (GestureAction.parse(value).needsMouse && !current.bindings.mouse) {
                        R.string.gesture_note_no_mouse
                    } else {
                        null
                    }
                if (note == null) label else context.getString(R.string.gesture_summary_note, label, context.getString(note))
            }
            pref.setOnPreferenceClickListener {
                // The value may have been changed by a profile from the PC since the tab was built.
                fill(pref, gesture)
                false
            }
            pref.setOnPreferenceChangeListener { _, chosen ->
                val value = chosen as? String ?: return@setOnPreferenceChangeListener true
                when {
                    value == GestureAction.KEYS || value.startsWith(GestureAction.KEYS_PREFIX) -> {
                        askKeys(context, pref, gesture)
                        false
                    }
                    value == GestureAction.MACRO || value.startsWith(GestureAction.MACRO_PREFIX) -> {
                        askMacro(context, pref, gesture)
                        false
                    }
                    else -> true
                }
            }
        }

        fun row(key: String, enabled: Boolean, summary: CharSequence?, reason: Int) {
            fragment.findPreference<Preference>(key)?.apply {
                isEnabled = enabled
                if (enabled) setSummary(summary) else setSummary(reason)
            }
        }

        fun refresh() {
            val current = settings()
            // The Touchpad acts on gestures that Direct touch leaves to the PC: a row or a
            // threshold is in use when either of them uses it.
            val claimed = GestureSettings.inUse(reader, current.bindings.mouse)
            val actions = current.bindings.actions
            val direct = current.effective == TouchMode.DIRECT
            val threeDrag = actions[Gesture.THREE_DRAG] != null && actions[Gesture.THREE_DRAG] != GestureAction.None
            for ((gesture, pref) in rows) {
                // Only the three-finger swipes are off everywhere, while three fingers drag; a
                // Direct touch note leaves the row open for the Touchpad.
                pref.isEnabled = !(threeDrag && gesture in Gesture.SWIPES3)
                fill(pref, gesture)
                // Asks the provider again; the value itself may not have changed.
                pref.summaryProvider = pref.summaryProvider
            }
            mode.summaryProvider = mode.summaryProvider
            row(
                GestureSettings.KEY_DIRECT_OVERRIDE, direct,
                context.getString(R.string.gesture_direct_override_summary), R.string.gesture_direct_override_unused
            )
            // Drag lock, its timeout and the edge push apply to every drag that holds a button.
            val drags = claimed.any {
                it.kind == GestureKind.MOTION &&
                    (actions[it] == GestureAction.Drag || actions[it] == GestureAction.DragRight)
            }
            row(
                GestureSettings.KEY_DRAG_LOCK, drags,
                context.getString(R.string.gesture_drag_lock_summary), R.string.gesture_drag_lock_unused
            )
            row(
                GestureSettings.KEY_DRAG_LOCK_SECONDS, drags && current.bindings.dragLock,
                context.getString(R.string.gesture_drag_lock_seconds_summary),
                if (drags) R.string.gesture_drag_lock_seconds_unused else R.string.gesture_drag_lock_unused
            )
            row(
                GestureSettings.KEY_DRAG_EDGE, drags,
                context.getString(R.string.gesture_drag_edge_summary), R.string.gesture_drag_lock_unused
            )
            row(
                GestureSettings.KEY_DOUBLE_TAP_MS,
                Gesture.ONE_TAPS.any { it in claimed } || Gesture.THREE_DOUBLE_TAP in claimed,
                context.getString(R.string.gesture_double_tap_ms_summary), R.string.gesture_double_tap_ms_unused
            )
            row(
                GestureSettings.KEY_TAP_DRAG_MS, Gesture.TAP_DRAG in claimed || Gesture.TWO_TAP_DRAG in claimed,
                context.getString(R.string.gesture_tap_drag_ms_summary), R.string.gesture_tap_drag_ms_unused
            )
            val scrollers = actions.filterValues { it == GestureAction.Scroll }.keys
            val scrolls = scrollers.any { it in claimed }
            val scrollReason = if (scrollers.isEmpty()) R.string.gesture_scroll_unused else R.string.gesture_scroll_windows
            row(
                GestureSettings.KEY_SCROLL_NATURAL, scrolls,
                context.getString(R.string.gesture_scroll_natural_summary), scrollReason
            )
            row(GestureSettings.KEY_SCROLL_SPEED, scrolls, null, scrollReason)
            // A list row shows its current choice.
            row(GestureSettings.KEY_SCROLL_INERTIA, scrolls, "%s", scrollReason)
            row(
                GestureSettings.KEY_ROTATE_SLOP, Gesture.ROTATE in claimed,
                context.getString(R.string.gesture_rotate_slop_summary),
                if (actions[Gesture.ROTATE] == GestureAction.None) {
                    R.string.gesture_rotate_slop_unused
                } else {
                    R.string.gesture_note_windows
                }
            )
            row(
                GestureSettings.KEY_EDGE_DP, Gesture.EDGES.any { it in claimed },
                context.getString(R.string.gesture_edge_dp_summary), R.string.gesture_edge_dp_unused
            )
            row(
                GestureSettings.KEY_PALM_DP, current.config.palm,
                context.getString(R.string.gesture_palm_dp_summary), R.string.gesture_palm_dp_unused
            )
        }
        refresh()

        // Follows every way a value can change: its own row, a reset, a profile from the PC.
        val listener = SharedPreferences.OnSharedPreferenceChangeListener { _, key ->
            if (key != null && key.startsWith("gesture_") && fragment.isAdded) refresh()
        }
        fragment.lifecycle.addObserver(object : DefaultLifecycleObserver {
            override fun onStart(owner: LifecycleOwner) {
                prefs.registerOnSharedPreferenceChangeListener(listener)
                refresh()
            }

            override fun onStop(owner: LifecycleOwner) {
                prefs.unregisterOnSharedPreferenceChangeListener(listener)
            }
        })
    }

    /**
     * The list of a gesture row. The "key combination" and "macro pad button" entries carry
     * the stored value when that is what is chosen, so the list shows it as selected.
     */
    private fun fill(pref: ListPreference, gesture: Gesture) {
        val context = pref.context
        val entries = context.resources.getStringArray(GestureLabels.entries(gesture.kind))
        val values = context.resources.getStringArray(GestureLabels.values(gesture.kind))
        val stored = pref.value.orEmpty()
        for (index in values.indices) {
            if (values[index] == GestureAction.KEYS && stored.startsWith(GestureAction.KEYS_PREFIX)) values[index] = stored
            if (values[index] == GestureAction.MACRO && stored.startsWith(GestureAction.MACRO_PREFIX)) values[index] = stored
        }
        pref.entries = entries
        pref.entryValues = values
    }

    private fun askKeys(context: Context, pref: ListPreference, gesture: Gesture) {
        val stored = pref.value.orEmpty()
        val input = EditText(context).apply {
            inputType = InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_FLAG_NO_SUGGESTIONS
            setSingleLine()
            if (stored.startsWith(GestureAction.KEYS_PREFIX)) setText(stored.substring(GestureAction.KEYS_PREFIX.length))
            setSelection(text.length)
        }
        val margin = (20 * context.resources.displayMetrics.density).toInt()
        val frame = FrameLayout(context).apply {
            setPadding(margin, 0, margin, 0)
            addView(input)
        }
        MaterialAlertDialogBuilder(context)
            .setTitle(R.string.gesture_keys_title)
            .setMessage(R.string.macro_keys_help)
            .setView(frame)
            .setPositiveButton(android.R.string.ok) { _, _ ->
                val text = input.text.toString().trim()
                when {
                    // Nothing typed is no action.
                    text.isEmpty() -> pref.value = GestureAction.None.value
                    // Refuse a combination the sender could not play back.
                    !Macro.isValid(text) ->
                        Toast.makeText(context, R.string.macro_keys_invalid, Toast.LENGTH_SHORT).show()
                    else -> pref.value = GestureAction.KEYS_PREFIX + text
                }
                fill(pref, gesture)
            }
            .setNegativeButton(android.R.string.cancel, null)
            .show()
    }

    private fun askMacro(context: Context, pref: ListPreference, gesture: Gesture) {
        val labels = MacroRepository(context).load().map { it.label }.filter { it.isNotBlank() }.distinct()
        if (labels.isEmpty()) {
            Toast.makeText(context, R.string.gesture_macro_empty, Toast.LENGTH_SHORT).show()
            return
        }
        MaterialAlertDialogBuilder(context)
            .setTitle(R.string.gesture_macro_title)
            .setItems(labels.toTypedArray()) { _, which ->
                pref.value = GestureAction.MACRO_PREFIX + labels[which]
                fill(pref, gesture)
            }
            .setNegativeButton(android.R.string.cancel, null)
            .show()
    }
}
