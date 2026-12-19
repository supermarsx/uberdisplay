package com.supermarsx.uberdisplay.transport

import android.content.Context
import android.content.pm.PackageManager
import android.hardware.usb.UsbAccessory
import android.hardware.usb.UsbManager
import android.os.Handler
import android.os.Looper
import com.supermarsx.uberdisplay.Diagnostics

/**
 * The tablet end of the direct USB link: the PC switches the tablet into Android's
 * accessory mode and both sides then read and write the cable itself. No USB debugging and
 * no network are involved.
 *
 * Owns the [AndroidAoapSession] (permission, open, detach), the thread that reads the
 * accessory and the thread that writes it. The sessions on the link are ordinary
 * [HostSession]s, started by [AccessorySessionLoop]. Everything that touches the accessory
 * runs on the main thread; the public calls may come from any thread.
 *
 * Only active while the listener runs and the Connection settings say "Direct USB".
 */
object AccessoryLink {
    /** What the USB status panel shows about the accessory link. */
    data class Status(
        /** The device has the accessory feature at all. */
        val supported: Boolean,
        /** A PC has put this tablet into accessory mode for this app. */
        val attached: Boolean,
        val permission: Boolean,
        /** The accessory is open and being read. */
        val open: Boolean,
        /** A host session is running on it. */
        val session: Boolean,
        /** The system permission question is on screen. */
        val awaitingPermission: Boolean,
        val error: String?
    )

    private class Io(
        val link: AndroidAoapSession.Link,
        val handoff: HandoffInputStream,
        val writer: AccessoryWriter
    )

    private val handler by lazy { Handler(Looper.getMainLooper()) }

    @Volatile
    private var app: Context? = null

    @Volatile
    private var settings = ConnectionSettings()

    @Volatile
    private var running = false

    @Volatile
    private var open = false

    @Volatile
    private var awaitingPermission = false

    @Volatile
    private var lastError: String? = null

    // Main thread only.
    private var aoap: AndroidAoapSession? = null
    private var io: Io? = null
    private var askedFor: UsbAccessory? = null

    fun install(context: Context) {
        app = context.applicationContext
    }

    /** Takes effect at once: choosing another USB mode closes the link, choosing this one opens it. */
    fun configure(next: ConnectionSettings) {
        settings = next
        if (running) post { sync(byUser = false) }
    }

    fun start() {
        running = true
        if (app == null) return
        post { sync(byUser = false) }
    }

    fun stop() {
        running = false
        if (TransportStatus.linkTransport == HostSession.TRANSPORT_ACCESSORY) {
            TransportStatus.tcpActive = false
        }
        TransportStatus.aoapState = TransportStatus.State.STOPPED
        if (app == null) return
        post { teardown() }
    }

    fun isRunning(): Boolean = running && settings.usbAccessory

    /** The system handed this app an accessory (which also grants the permission). */
    fun onAttached() = post {
        askedFor = null
        lastError = null
        sync(byUser = false)
    }

    /** A screen came to the front: pick up an accessory that was attached meanwhile. */
    fun refresh() {
        if (running) post { sync(byUser = false) }
    }

    /** The user asked to connect: the permission question may be shown again. */
    fun connectFromUser() = post {
        lastError = null
        sync(byUser = true)
    }

    fun status(context: Context): Status {
        val usb = context.getSystemService(Context.USB_SERVICE) as? UsbManager
        val accessory = accessory(usb)
        return Status(
            supported = context.packageManager.hasSystemFeature(PackageManager.FEATURE_USB_ACCESSORY),
            attached = accessory != null,
            permission = accessory != null && runCatching { usb?.hasPermission(accessory) == true }
                .getOrDefault(false),
            open = open,
            session = TransportStatus.tcpActive &&
                TransportStatus.linkTransport == HostSession.TRANSPORT_ACCESSORY,
            awaitingPermission = awaitingPermission,
            error = lastError
        )
    }

    private fun post(action: () -> Unit) {
        if (app == null) return
        if (Looper.myLooper() == Looper.getMainLooper()) action() else handler.post(action)
    }

    private fun accessory(usb: UsbManager?): UsbAccessory? = try {
        usb?.accessoryList?.firstOrNull { AndroidAoapSession.matchesProfile(it) }
    } catch (_: RuntimeException) {
        null
    }

    private fun sync(byUser: Boolean) {
        val context = app ?: return
        if (!running || !settings.usbAccessory) {
            teardown()
            return
        }
        val usb = context.getSystemService(Context.USB_SERVICE) as? UsbManager
        val accessory = accessory(usb)
        if (usb == null || accessory == null) {
            if (io != null || aoap != null) teardown()
            askedFor = null
            TransportStatus.aoapState = TransportStatus.State.WAITING
            return
        }
        if (io != null) return
        if (!usb.hasPermission(accessory)) {
            // Asked once per attach on our own account: a "no" must not bring the question
            // straight back when the screen resumes.
            if (!byUser && askedFor == accessory) return
            askedFor = accessory
        }
        try {
            val session = aoap ?: AndroidAoapSession(context, listener).also { aoap = it }
            session.connectFromUser(accessory)
        } catch (e: RuntimeException) {
            fail("usb_accessory_open_failed", e)
        }
    }

    private val listener = object : AndroidAoapSession.Listener {
        override fun onState(status: AoapSessionGate.Status) {
            Diagnostics.logInfo("usb_accessory_state $status")
            when (status) {
                AoapSessionGate.Status.OPEN -> {
                    awaitingPermission = false
                    val link = aoap?.current() ?: return
                    if (io?.link !== link) openIo(link)
                }
                AoapSessionGate.Status.AWAITING_PERMISSION -> awaitingPermission = true
                AoapSessionGate.Status.UNAVAILABLE -> {
                    // Unplugged, permission refused, or the open failed.
                    awaitingPermission = false
                    closeIo()
                    TransportStatus.aoapState = TransportStatus.State.WAITING
                }
            }
        }

        override fun onError(error: Exception) = fail("usb_accessory_error", error)
    }

    private fun openIo(link: AndroidAoapSession.Link) {
        closeIo()
        val handoff = HandoffInputStream()
        val writer = AccessoryWriter(link.output, onFailure = { error ->
            handler.post { if (io?.link === link) fail("usb_accessory_write_failed", error) }
        })
        val current = Io(link, handoff, writer)
        io = current
        open = true
        lastError = null
        TransportStatus.aoapState = TransportStatus.State.LISTENING
        writer.start()
        daemon("usb-accessory-reader") {
            AccessoryPump(link.input, handoff).run()
            // The accessory stopped giving bytes: unplugged or closed.
            handler.post { if (io === current) teardown() }
        }
        daemon("usb-accessory-session") {
            AccessorySessionLoop(handoff, writer, { settings }).run()
        }
    }

    private fun daemon(name: String, body: () -> Unit) {
        Thread(body, name).apply { isDaemon = true }.start()
    }

    /** Ends the streams of the open link; the accessory itself is closed by its owner. */
    private fun closeIo() {
        val current = io ?: return
        io = null
        open = false
        runCatching { current.writer.send(AccessoryCodec.controlChunk(AccessoryCodec.CONTROL_BYE)) }
        current.handoff.close()
        current.writer.close(drainMs = BYE_DRAIN_MS)
    }

    private fun teardown() {
        closeIo()
        awaitingPermission = false
        val session = aoap
        aoap = null
        if (session != null) {
            try {
                session.close()
            } catch (e: Exception) {
                Diagnostics.logError("usb_accessory_close_failed ${e.message}")
            }
        }
        TransportStatus.aoapState =
            if (running && settings.usbAccessory) TransportStatus.State.WAITING else TransportStatus.State.STOPPED
    }

    private fun fail(what: String, error: Exception) {
        Diagnostics.logError("$what ${error.javaClass.simpleName}: ${error.message}")
        lastError = error.message ?: error.javaClass.simpleName
        teardown()
    }

    private const val BYE_DRAIN_MS = 150L
}
