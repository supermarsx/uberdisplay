package com.supermarsx.uberdisplay.help

import android.content.Context
import android.os.Handler
import android.os.Looper
import java.util.concurrent.Executor
import java.util.concurrent.Executors

/**
 * Reads the help bundle from the app's assets, once, off the main thread. The same thread
 * runs the searches, so they never wait behind anything but each other.
 */
object HelpRepository {
    const val ASSET = "help/help.json"

    /** One background thread for loading and searching. */
    val worker: Executor = Executors.newSingleThreadExecutor { task ->
        Thread(task, "help").apply { isDaemon = true }
    }
    private val main = Handler(Looper.getMainLooper())

    @Volatile
    private var cached: HelpModel.Bundle? = null

    /** Calls [done] on the main thread with the bundle, or null when it could not be read. */
    fun load(context: Context, done: (HelpModel.Bundle?) -> Unit) {
        cached?.let {
            done(it)
            return
        }
        val app = context.applicationContext
        worker.execute {
            val bundle = cached ?: try {
                val text = app.assets.open(ASSET).use { it.readBytes().toString(Charsets.UTF_8) }
                HelpModel.parse(text).also { cached = it }
            } catch (_: java.io.IOException) {
                null
            } catch (_: HelpJson.ParseException) {
                null
            }
            main.post { done(bundle) }
        }
    }
}
