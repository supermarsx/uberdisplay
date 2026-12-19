package com.supermarsx.uberdisplay.help

/**
 * Where the `android:` links of the documentation lead: a Settings tab or a screen of the
 * app. Screens are named by class name, so this file has no compile-time tie to them; the
 * unit test checks that each class exists. Keep the keys in step with `ANDROID_TARGETS` in
 * `pc/scripts/help.mjs`.
 */
object HelpLinks {
    private const val APP = "com.supermarsx.uberdisplay"
    const val SETTINGS_CLASS = "$APP.settings.SettingsActivity"

    /** `SettingsActivity.EXTRA_TAB`: the preference XML (a resource id) of the tab to open on. */
    const val SETTINGS_TAB_EXTRA = "tab"

    /** Settings tabs, by the name of their preference XML. */
    val settingsTabs: Map<String, String> = mapOf(
        "settings/connection" to "prefs_connection",
        "settings/pcs" to "prefs_pcs",
        // The PCs were a screen of their own before they became a Settings tab.
        "screen/pcs" to "prefs_pcs",
        "settings/display" to "prefs_display",
        "settings/input" to "prefs_input",
        "settings/pen" to "prefs_pen",
        "settings/advanced" to "prefs_advanced",
        "settings/about" to "prefs_about"
    )

    val screens: Map<String, String> = mapOf(
        "screen/guide" to "$APP.ui.OnboardingActivity",
        "screen/pair" to "$APP.pairing.PairActivity",
        "screen/pentest" to "$APP.ui.PenTestActivity",
        "screen/sonarpen" to "$APP.sonarpen.SonarPenCalibrationActivity",
        "screen/diagnostics" to "$APP.diagnostics.DiagnosticsActivity",
        "screen/permissions" to "$APP.ui.PermissionsActivity"
    )

    /** [target] is what follows `android:` in a link. */
    fun isKnown(target: String): Boolean = target in settingsTabs || target in screens
}
