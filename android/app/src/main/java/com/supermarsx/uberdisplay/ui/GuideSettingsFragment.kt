package com.supermarsx.uberdisplay.ui

import android.content.Intent
import android.os.Bundle
import androidx.preference.Preference
import androidx.preference.PreferenceFragmentCompat
import androidx.recyclerview.widget.GridLayoutManager
import androidx.recyclerview.widget.RecyclerView
import com.google.android.material.dialog.MaterialAlertDialogBuilder
import com.supermarsx.uberdisplay.R
import com.supermarsx.uberdisplay.input.MacroRepository
import com.supermarsx.uberdisplay.power.BatterySaver
import com.supermarsx.uberdisplay.settings.SettingsActivity

/**
 * A handful of real settings inside a step of the setup guide. They are ordinary
 * preferences with the keys of the Settings tabs, so the guide and Settings always show
 * and store the same values. Two columns on wide screens, one on narrow ones.
 */
class GuideSettingsFragment : PreferenceFragmentCompat() {
    override fun onCreatePreferences(savedInstanceState: Bundle?, rootKey: String?) = inflate()

    private fun inflate() {
        setPreferencesFromResource(requireArguments().getInt(ARG_SCREEN), null)
        // The refresh rates on offer are the display's own.
        findPreference<androidx.preference.ListPreference>(RefreshMode.KEY)?.let { RefreshSetting.bind(it) }
        for ((key, tab) in MORE) {
            findPreference<Preference>(key)?.setOnPreferenceClickListener {
                startActivity(
                    Intent(requireContext(), SettingsActivity::class.java)
                        .putExtra(SettingsActivity.EXTRA_TAB, tab)
                )
                true
            }
        }
        findPreference<Preference>("guide_macro_starter")?.setOnPreferenceClickListener {
            chooseStarter()
            true
        }
        findPreference<Preference>("screen_test_open")?.setOnPreferenceClickListener {
            startActivity(
                Intent(requireContext(), com.supermarsx.uberdisplay.screentest.ScreenTestActivity::class.java)
            )
            true
        }
        // The touch input mode (with what Automatic can know today) and the gesture test page.
        com.supermarsx.uberdisplay.settings.GesturePrefs.wire(this)
        com.supermarsx.uberdisplay.settings.MacroPadPrefs.wire(this)
    }

    override fun onCreateLayoutManager(): RecyclerView.LayoutManager {
        val columns = if (resources.getBoolean(R.bool.two_pane)) 2 else 1
        return GridLayoutManager(requireContext(), columns)
    }

    private var shown = false

    override fun onResume() {
        super.onResume()
        // Settings may have been opened from here and changed things: read the values again.
        if (shown) inflate()
        shown = true
        updateStarter()
        updateBattery()
    }

    private fun updateBattery() {
        val context = requireContext()
        findPreference<Preference>("battery_status")?.summary = BatterySaver.describe(context)
        findPreference<Preference>("battery_optimisation")?.apply {
            setSummary(
                if (BatterySaver.exempt(context)) R.string.battery_optimisation_exempt
                else R.string.battery_optimisation_restricted
            )
            setOnPreferenceClickListener {
                BatterySaver.openOptimisationSettings(context)
                true
            }
        }
    }

    private fun updateStarter() {
        val pref = findPreference<Preference>("guide_macro_starter") ?: return
        val buttons = MacroRepository(requireContext()).load()
        pref.summary = when (starterOf(buttons.map { it.label to it.keys }, defaults())) {
            Starter.EMPTY -> getString(R.string.guide_macro_starter_summary_empty)
            Starter.GENERAL -> getString(R.string.guide_macro_starter_summary_default, buttons.size)
            Starter.CUSTOM -> getString(R.string.guide_macro_starter_summary_custom, buttons.size)
        }
    }

    private fun defaults() = MacroRepository.defaults().map { it.label to it.keys }

    private fun chooseStarter() {
        val context = requireContext()
        val repository = MacroRepository(context)
        val current = repository.load()
        val kind = starterOf(current.map { it.label to it.keys }, defaults())
        val labels = arrayOf(
            getString(R.string.guide_macro_starter_keep, current.size),
            getString(R.string.guide_macro_starter_general),
            getString(R.string.guide_macro_starter_empty)
        )
        MaterialAlertDialogBuilder(context)
            .setTitle(R.string.guide_macro_starter)
            .setItems(labels) { _, which ->
                val apply: () -> Unit = when (which) {
                    1 -> { { repository.reset() } }
                    2 -> { { repository.save(emptyList()) } }
                    else -> return@setItems
                }
                // A pad the user made is never replaced without asking.
                if (needsConfirmation(kind)) {
                    MaterialAlertDialogBuilder(context)
                        .setTitle(R.string.guide_macro_replace_title)
                        .setMessage(getString(R.string.guide_macro_replace_message, current.size))
                        .setPositiveButton(R.string.guide_macro_replace) { _, _ ->
                            apply()
                            updateStarter()
                        }
                        .setNegativeButton(android.R.string.cancel, null)
                        .show()
                } else {
                    apply()
                    updateStarter()
                }
            }
            .show()
    }

    enum class Starter { EMPTY, GENERAL, CUSTOM }

    companion object {
        private const val ARG_SCREEN = "screen"

        private val MORE = listOf(
            "guide_more_display" to R.xml.prefs_display,
            "guide_more_keyboard" to R.xml.prefs_input,
            "guide_more_macro" to R.xml.prefs_input,
            "guide_more_touchpad" to R.xml.prefs_input,
            "guide_more_deck" to R.xml.prefs_input,
            "guide_more_battery" to R.xml.prefs_advanced
        )

        fun newInstance(screenRes: Int) = GuideSettingsFragment().apply {
            arguments = Bundle().apply { putInt(ARG_SCREEN, screenRes) }
        }

        /** What the pad holds now, as label/keys pairs compared with the starter set. */
        fun starterOf(current: List<Pair<String, String>>, defaults: List<Pair<String, String>>): Starter = when {
            current.isEmpty() -> Starter.EMPTY
            current == defaults -> Starter.GENERAL
            else -> Starter.CUSTOM
        }

        /** Only a pad that differs from both starter choices holds work that could be lost. */
        fun needsConfirmation(current: Starter): Boolean = current == Starter.CUSTOM
    }
}
