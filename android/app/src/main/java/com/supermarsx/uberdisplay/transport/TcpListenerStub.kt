package com.supermarsx.uberdisplay.transport

import com.supermarsx.uberdisplay.Diagnostics
import java.net.InetSocketAddress
import java.net.NetworkInterface
import java.net.ServerSocket
import java.net.Socket

/**
 * Accepts one host at a time on the configured TCP port. The same listener serves Wi-Fi,
 * Ethernet and two of the USB modes: through `adb forward` the host arrives as a loopback
 * connection, and with USB tethering on the tether's network interface. The socket is bound
 * to every interface, so a tether that comes up later is covered without a restart.
 */
class TcpListenerStub(
    port: Int = TcpTransportStub.DEFAULT_PORT
) {
    /** Applied to the next [start] (port) and to the next connection (everything else). */
    @Volatile
    var settings: ConnectionSettings = ConnectionSettings(port = port)

    private val lock = Any()

    @Volatile
    private var running = false

    // Bumped on every start and stop so a thread from an earlier run cannot touch new state.
    @Volatile
    private var generation = 0

    @Volatile
    private var serverSocket: ServerSocket? = null

    @Volatile
    private var thread: Thread? = null

    @Volatile
    private var clientSocket: Socket? = null

    fun start() {
        synchronized(lock) {
            if (running) return
            running = true
            val token = ++generation
            val port = settings.port
            TransportStatus.tcpPort = port
            TransportStatus.tcpState = TransportStatus.State.LISTENING
            thread = Thread({ runServer(token, port) }, "tcp-listener").also { it.start() }
        }
    }

    fun stop() {
        synchronized(lock) {
            running = false
            generation++
            runCatching { serverSocket?.close() }
            // Reads may not time out, so closing the client socket is what ends the session.
            runCatching { clientSocket?.close() }
            HostApprovals.cancel()
            clientSocket = null
            serverSocket = null
            thread?.interrupt()
            thread = null
            // The session thread reports its own end a moment later; a caller that restarts
            // the listener right away must already see the link as down.
            if (TransportStatus.linkTransport != HostSession.TRANSPORT_ACCESSORY) {
                TransportStatus.tcpActive = false
            }
            TransportStatus.tcpState = TransportStatus.State.STOPPED
        }
    }

    fun isRunning(): Boolean = running

    fun getPort(): Int = settings.port

    private fun current(token: Int): Boolean = running && generation == token

    private fun runServer(token: Int, port: Int) {
        try {
            val server = bind(token, port) ?: return
            server.use {
                synchronized(lock) {
                    if (!current(token)) return
                    serverSocket = server
                }
                while (current(token)) {
                    val socket = server.accept()
                    if (!current(token)) {
                        runCatching { socket.close() }
                        return
                    }
                    handleConnection(socket, token)
                }
            }
        } catch (e: Exception) {
            if (current(token)) Diagnostics.logError("tcp_listener_failed port=$port", e)
        } finally {
            synchronized(lock) {
                if (current(token)) {
                    running = false
                    serverSocket = null
                    TransportStatus.tcpState = TransportStatus.State.STOPPED
                }
            }
        }
    }

    /** The previous listener may still be letting go of the port, so try a few times. */
    private fun bind(token: Int, port: Int): ServerSocket? {
        var failure: Exception? = null
        for (attempt in 0 until BIND_ATTEMPTS) {
            if (!current(token)) return null
            val server = ServerSocket()
            try {
                server.reuseAddress = true
                server.bind(InetSocketAddress(port))
                return server
            } catch (e: Exception) {
                failure = e
                runCatching { server.close() }
                try {
                    Thread.sleep(BIND_RETRY_MS)
                } catch (_: InterruptedException) {
                    return null
                }
            }
        }
        throw failure ?: IllegalStateException("bind failed")
    }

    private fun handleConnection(socket: Socket, token: Int) {
        val config = settings
        val remote = socket.inetAddress
        val address = remote?.hostAddress ?: "?"
        val loopback = remote?.isLoopbackAddress == true
        try {
            clientSocket = socket
            // An input-only session (for example the keyboard) can be silent for a long
            // time, so by default rely on TCP keep-alive instead of a read timeout.
            socket.soTimeout = config.idleTimeoutSec * 1000
            socket.keepAlive = config.keepAlive
            socket.tcpNoDelay = config.noDelay
            // The session itself is the same whatever carries it; see HostSession.
            HostSession(
                config = config,
                admit = { admit(socket, config, address, loopback) },
                stillWanted = { current(token) }
            ).run(socket.getInputStream(), socket.getOutputStream(), address)
        } catch (e: Exception) {
            if (current(token)) Diagnostics.logError("tcp_connection_failed ${e.javaClass.simpleName}: ${e.message}")
        } finally {
            runCatching { socket.close() }
            // A newer run may already own this; only clear what is still ours.
            if (clientSocket === socket) clientSocket = null
        }
    }

    private fun admit(
        socket: Socket,
        config: ConnectionSettings,
        address: String,
        loopback: Boolean
    ): Boolean {
        val local = socket.localAddress
        val kind = HostPolicy.kindOf(
            runCatching { NetworkInterface.getByInetAddress(local)?.name }.getOrNull(),
            loopback || local?.isLoopbackAddress == true
        )
        if (!HostPolicy.networkAllows(config.network, kind, config.usbTether)) return false
        val allowed = when (HostPolicy.decide(config, address, loopback, kind)) {
            HostPolicy.Decision.ALLOW -> true
            HostPolicy.Decision.DENY -> false
            HostPolicy.Decision.ASK -> HostApprovals.ask(address, loopback)
        }
        // How this host arrived, for the list of remembered PCs.
        if (allowed) TransportStatus.lastHostRoute = HostRegistry.routeOf(kind)
        return allowed
    }

    private companion object {
        const val BIND_ATTEMPTS = 5
        const val BIND_RETRY_MS = 200L
    }
}
