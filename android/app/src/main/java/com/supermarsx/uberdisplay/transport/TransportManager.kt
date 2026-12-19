package com.supermarsx.uberdisplay.transport

/** Remembers which way the user asked to be reached; the listeners do the work. */
class TransportManager(
    private val tcp: TcpTransportStub = TcpTransportStub()
) {
    enum class Mode {
        TCP,
        AOAP
    }

    private var activeMode: Mode = Mode.TCP
    private var usbRunning = false

    fun setMode(mode: Mode) {
        if (activeMode == mode) return
        stop()
        activeMode = mode
    }

    fun start() {
        when (activeMode) {
            Mode.TCP -> tcp.start()
            Mode.AOAP -> usbRunning = true
        }
    }

    fun stop() {
        tcp.stop()
        usbRunning = false
    }

    fun isRunning(): Boolean {
        return tcp.isRunning() || usbRunning
    }
}
