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

    /**
     * True only while a host session is open, as opposed to merely listening. Despite the
     * name this covers every transport; [linkTransport] says which one.
     */
    @Volatile
    var tcpActive: Boolean = false

    /** [HostSession.TRANSPORT_TCP] or [HostSession.TRANSPORT_ACCESSORY] while linked, else empty. */
    @Volatile
    var linkTransport: String = ""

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

    /** How that PC arrived: one of the `ROUTE_` values of [HostRegistry], or empty. */
    @Volatile
    var lastHostRoute: String = ""

    /** The id the connected PC reported in `HostInfo` (32 hex), or empty. */
    @Volatile
    var lastHostId: String = ""

    /** The port the listener was last started on. */
    @Volatile
    var tcpPort: Int = 1445

    /** Bytes read from hosts since the app started, handshake and chunk headers included. */
    @Volatile
    var bytesIn: Long = 0

    /** Bytes written to hosts since the app started. */
    @Volatile
    var bytesOut: Long = 0

    /** Why the most recent host session ended, in plain words; empty before the first one ends. */
    @Volatile
    var lastDisconnectReason: String = ""

    /** Wall-clock time the most recent host session ended, or 0. */
    @Volatile
    var lastDisconnectAt: Long = 0
}
