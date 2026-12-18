package com.supermarsx.uberdisplay

import androidx.preference.PreferenceManager
import androidx.test.core.app.ActivityScenario
import androidx.test.espresso.Espresso.onView
import androidx.test.espresso.action.ViewActions.click
import androidx.test.espresso.assertion.ViewAssertions.matches
import androidx.test.espresso.matcher.ViewMatchers.isDisplayed
import androidx.test.espresso.matcher.ViewMatchers.withId
import androidx.test.espresso.matcher.ViewMatchers.withText
import androidx.test.ext.junit.runners.AndroidJUnit4
import com.supermarsx.uberdisplay.settings.SettingsActivity
import org.junit.Test
import org.junit.runner.RunWith

@RunWith(AndroidJUnit4::class)
class SonarPenSettingsTest {
    @Test
    fun settingsOfferSensitivityAndOpenAnIdleLocalTest() {
        ActivityScenario.launch(SettingsActivity::class.java).use { scenario ->
            scenario.onActivity { activity ->
                PreferenceManager.getDefaultSharedPreferences(activity)
                    .edit().putString("sonarpen_pressure_curve", "1").commit()
            }
            // Settings are tabbed; the SonarPen options live on the Pen tab.
            onView(withText(R.string.tab_pen)).perform(click())
            onView(withText(R.string.sonarpen_pressure_curve)).perform(click())
            onView(withText("Low")).perform(click())
            scenario.onActivity { activity ->
                val prefs = PreferenceManager.getDefaultSharedPreferences(activity)
                org.junit.Assert.assertEquals("0", prefs.getString("sonarpen_pressure_curve", null))
            }

            onView(withText(R.string.sonarpen_calibrate)).perform(click())
            onView(withId(R.id.sonarpenToggleTest))
                .check(matches(withText(R.string.sonarpen_start_test)))
            onView(withText(R.string.sonarpen_test_idle)).check(matches(isDisplayed()))
        }
    }
}
