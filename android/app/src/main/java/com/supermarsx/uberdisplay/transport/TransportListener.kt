package com.supermarsx.uberdisplay.transport

class TransportListener(
    private val tcpListener: TcpListenerStub = TcpListenerStub()
) {
    /** Takes effect on the next start (port) and the next connection (everything else). */
    fun configure(settings: ConnectionSettings) {
        tcpListener.settings = settings
        AccessoryLink.configure(settings)
    }

    fun start() {
        // The TCP listener reports its own state, including a failure to bind the port. It
        // runs in every mode; whichever link gets a host first keeps it.
        tcpListener.start()
        AccessoryLink.start()
    }

    fun stop() {
        tcpListener.stop()
        AccessoryLink.stop()
    }

    fun isRunning(): Boolean {
        return tcpListener.isRunning() || AccessoryLink.isRunning()
    }
}
