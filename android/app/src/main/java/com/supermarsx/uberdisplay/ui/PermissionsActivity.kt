package com.supermarsx.uberdisplay.ui

import android.os.Bundle
import android.view.ViewGroup
import android.widget.LinearLayout
import android.widget.TextView
import androidx.appcompat.app.AppCompatActivity
import androidx.core.widget.TextViewCompat
import androidx.fragment.app.FragmentContainerView
import com.google.android.material.appbar.MaterialToolbar
import com.supermarsx.uberdisplay.R

/** Settings → Permissions: the same list as the setup guide's permissions step. */
class PermissionsActivity : AppCompatActivity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        val pad = (16 * resources.displayMetrics.density).toInt()
        val root = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            fitsSystemWindows = true
        }
        val toolbar = MaterialToolbar(this).apply {
            setTitle(R.string.perm_title)
            setNavigationIcon(androidx.appcompat.R.drawable.abc_ic_ab_back_material)
            setNavigationContentDescription(androidx.appcompat.R.string.abc_action_bar_up_description)
            setNavigationOnClickListener { finish() }
        }
        root.addView(toolbar, ViewGroup.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT))
        val intro = TextView(this).apply {
            setText(R.string.perm_intro)
            TextViewCompat.setTextAppearance(this, R.style.TextAppearance_UD_Body)
            setPadding(pad, 0, pad, pad / 2)
        }
        root.addView(intro)
        val holder = FragmentContainerView(this).apply {
            id = R.id.permissionsHolder
            setPadding(pad, 0, pad, pad)
        }
        root.addView(holder, LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, 0, 1f))
        setContentView(root)
        if (savedInstanceState == null) {
            supportFragmentManager.beginTransaction()
                .replace(R.id.permissionsHolder, PermissionsFragment())
                .commit()
        }
    }
}
