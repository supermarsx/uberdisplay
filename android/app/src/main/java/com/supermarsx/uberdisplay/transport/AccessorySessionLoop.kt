package com.supermarsx.uberdisplay.transport

import com.supermarsx.uberdisplay.Diagnostics
import java.io.ByteArrayInputStream
import java.io.IOException
import java.io.InputStream
import java.io.SequenceInputStream

/**
 * Copies whole USB transfers from the accessory into a [HandoffInputStream]. Every read asks
 * for 16 KiB: a smaller read returns the start of a transfer and the rest of it is lost.
 * Runs on its own daemon thread, which nobody waits for, because the read cannot be
 * interrupted and may outlive the link.
 */
class AccessoryPump(private val source: InputStream, private val handoff: HandoffInputStream) : Runnable {
    override fun run() {
        val transfer = ByteArray(TRANSFER_BYTES)
        try {
            while (!handoff.closed) {
                val count = source.read(transfer, 0, transfer.size)
                if (count < 0) break
                if (!handoff.put(transfer, count)) break
            }
        } catch (_: IOException) {
            // Unplugged, or closed under us.
        } finally {
            handoff.finish()
        }
    }

    companion object {
        const val TRANSFER_BYTES = 16 * 1024
    }
}

/**
 * Serves hosts on one open accessory link, one after another: waits for a session start,
 * answers it, checks the hello and hands the stream to a [HostSession]; when that ends
 * (goodbye, silence, lost framing, or another transport already has a host) it goes back to
 * waiting. Returns when the link ends or is closed.
 */
class AccessorySessionLoop(
    private val input: HandoffInputStream,
    private val writer: AccessoryWriter,
    private val settings: () -> ConnectionSettings,
    private val newSession: (ConnectionSettings, TcpPacketLoop.Control) -> HostSession = { config, control ->
        HostSession(
            config,
            // The cable needs no approval, but a PC blocked on the PCs screen stays out.
            admit = {
                val allowed = !HostPolicy.blocked(config, KnownHosts.USB_ACCESSORY)
                if (allowed) TransportStatus.lastHostRoute = HostRegistry.ROUTE_USB_DIRECT
                allowed
            },
            control = control,
            transport = HostSession.TRANSPORT_ACCESSORY
        )
    }
) : Runnable {
    /** Sessions that got as far as a valid hello. */
    @Volatile
    var sessions = 0
        private set

    override fun run() {
        val opening = AccessoryCodec.Opening(input)
        try {
            while (!input.closed) {
                input.readTimeoutMs = 0
                val nonce = opening.awaitStart() ?: return
                writer.send(AccessoryCodec.reply(nonce))
                input.readTimeoutMs = AccessoryCodec.HELLO_TIMEOUT_MS
                val hello = opening.readHello()
                if (hello == null) {
                    Diagnostics.logInfo("usb_accessory_start_without_hello")
                    continue
                }
                sessions++
                serve(hello + opening.takeReplay())
            }
        } catch (e: IOException) {
            if (!input.closed) Diagnostics.logError("usb_accessory_link_ended ${e.message}")
        }
    }

    private fun serve(head: ByteArray) {
        val control = AccessoryCodec.SessionControl()
        input.readTimeoutMs = AccessoryCodec.IDLE_TIMEOUT_MS
        writer.heartbeat = true
        val outcome = try {
            newSession(settings(), control)
                .run(SequenceInputStream(ByteArrayInputStream(head), input), writer.stream, KnownHosts.USB_ACCESSORY)
        } finally {
            writer.heartbeat = false
        }
        Diagnostics.logInfo("usb_accessory_session outcome=$outcome bye=${control.byeReceived}")
        // Tell a host that is still there that this session is over, so it starts a new one.
        if (!control.byeReceived && !input.closed) {
            writer.send(AccessoryCodec.controlChunk(AccessoryCodec.CONTROL_BYE))
        }
    }
}
