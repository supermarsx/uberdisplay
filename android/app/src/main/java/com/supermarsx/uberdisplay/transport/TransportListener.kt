package com.supermarsx.uberdisplay.transport

class TransportListener(
    private val tcpListener: TcpListenerStub = TcpListenerStub(),
    private val aoapListener: AoapListenerStub = AoapListenerStub()
) {
    /** Takes effect on the next start (port) and the next connection (everything else). */
    fun configure(settings: ConnectionSettings) {
        tcpListener.settings = settings
    }

    fun start() {
        // The TCP listener reports its own state, including a failure to bind the port.
        tcpListener.start()
        aoapListener.start()
    }

    fun stop() {
        tcpListener.stop()
        aoapListener.stop()
    }

    fun isRunning(): Boolean {
        return tcpListener.isRunning() || aoapListener.isRunning()
    }
}
