package com.supermarsx.uberdisplay.transport

object TransportStatus {
    enum class State {
        STOPPED,
        LISTENING,
        WAITING
    }

    @Volatile
    var tcpState: State = State.STOPPED

    @Volatile
    var aoapState: State = State.STOPPED

    /** True only while a host socket is open, as opposed to merely listening. */
    @Volatile
    var tcpActive: Boolean = false

    @Volatile
    var tcpConnections: Int = 0

    @Volatile
    var lastTcpConnectionAt: Long = 0

    @Volatile
    var tcpPacketsIn: Int = 0

    @Volatile
    var tcpPacketsOut: Int = 0

    /** Connections turned away by the "listen on" or "allowed PCs" settings. */
    @Volatile
    var tcpRejected: Int = 0

    /** Address of the PC that connected most recently, or empty. */
    @Volatile
    var lastHostAddress: String = ""

    /** The port the listener was last started on. */
    @Volatile
    var tcpPort: Int = 1445
}
