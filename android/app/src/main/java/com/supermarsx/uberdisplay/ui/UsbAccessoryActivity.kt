package com.supermarsx.uberdisplay.ui

import android.app.Activity
import android.content.Intent
import android.os.Bundle
import com.supermarsx.uberdisplay.Diagnostics
import com.supermarsx.uberdisplay.MainActivity
import com.supermarsx.uberdisplay.transport.AccessoryLink

/**
 * Where Android delivers "a PC put this tablet into accessory mode for UberDisplay". Only an
 * activity can receive that, and receiving it this way is what grants the app permission to
 * open the accessory without a second question. It shows nothing: it tells the link and
 * gets out of the way, opening Home only when the app was not already on screen.
 */
class UsbAccessoryActivity : Activity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        Diagnostics.logInfo("usb_accessory_attached action=${intent?.action}")
        AccessoryLink.onAttached()
        if (isTaskRoot) startActivity(Intent(this, MainActivity::class.java))
        finish()
    }
}
