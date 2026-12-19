package com.supermarsx.uberdisplay.settings

import android.content.res.Resources
import org.xmlpull.v1.XmlPullParser

/**
 * The default of every setting, read from the preference XML itself (`android:defaultValue`)
 * so "changed from default" and "reset" stay right as settings are added.
 */
object SettingsDefaults {
    enum class Type { BOOL, INT, TEXT }

    /** [default] is a Boolean, an Int, or a String (null when the XML gives none). */
    class Spec(val key: String, val type: Type, val default: Any?)

    private const val ANDROID_NS = "http://schemas.android.com/apk/res/android"

    /** The value type a preference element stores, or null for rows that store nothing. */
    fun typeOf(tag: String): Type? = when (tag.substringAfterLast('.')) {
        "SwitchPreferenceCompat", "SwitchPreference", "CheckBoxPreference" -> Type.BOOL
        "SeekBarPreference" -> Type.INT
        "ListPreference", "DropDownPreference", "EditTextPreference", "KeyboardLocalePreference",
        "KeyboardLocaleListPreference" -> Type.TEXT
        else -> null
    }

    /** Turns the attribute text into the stored type. A missing default is false, 0 or null. */
    fun typed(type: Type, raw: String?): Any? = when (type) {
        Type.BOOL -> raw == "true"
        Type.INT -> raw?.trim()?.toIntOrNull() ?: 0
        Type.TEXT -> raw
    }

    /** True when [stored] is a real change; an unset value and empty text count as default. */
    fun differs(spec: Spec, stored: Any?): Boolean {
        if (stored == null) return false
        return when (spec.type) {
            Type.TEXT -> (stored as? String).orEmpty() != (spec.default as? String).orEmpty()
            else -> stored != spec.default
        }
    }

    fun load(resources: Resources, xml: Int): Map<String, Spec> {
        val specs = LinkedHashMap<String, Spec>()
        val parser = resources.getXml(xml)
        try {
            var event = parser.eventType
            while (event != XmlPullParser.END_DOCUMENT) {
                if (event == XmlPullParser.START_TAG) {
                    val type = typeOf(parser.name)
                    val key = parser.getAttributeValue(ANDROID_NS, "key")
                    if (type != null && key != null) {
                        val raw = parser.getAttributeValue(ANDROID_NS, "defaultValue")
                        specs[key] = Spec(key, type, typed(type, raw))
                    }
                }
                event = parser.next()
            }
        } finally {
            parser.close()
        }
        return specs
    }
}
