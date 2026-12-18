package com.supermarsx.uberdisplay.protocol

import com.supermarsx.uberdisplay.AppServices
import com.supermarsx.uberdisplay.transport.TransportOutbox
import com.supermarsx.uberdisplay.transport.TransportStatus

/**
 * Reassembles host packets from stream chunks and routes video to the decoder. The handlers
 * are parameters so the reassembly can be tested without a decoder.
 */
class StreamChunkParser(
    private val onConfigure: (Packet.Configure) -> Unit = { AppServices.decoderController.onConfigure(it) },
    private val onFrame: (Packet.Frame) -> Unit = {
        AppServices.decoderController.onFrame(it.data, it.timestamp100ns, it.keyframe)
    },
    private val onOther: (Packet) -> Unit = { com.supermarsx.uberdisplay.transport.HostLink.dispatch(it) }
) {
    private val buffers = HashMap<Int, StreamBuffer>()
    private val reader = SimplePacketReader()
    private val framedWriter = FramedPacketWriter()
    private var lastEncoderId: Int? = null

    /** Packets and video frames parsed so far, for the rate-limited diagnostics summary. */
    var packetCount = 0L
        private set
    var frameCount = 0L
        private set

    fun appendChunk(streamId: Int, chunk: ByteArray) = appendChunk(streamId, chunk, 0, chunk.size)

    fun appendChunk(streamId: Int, chunk: ByteArray, offset: Int, length: Int) {
        val buffer = buffers.getOrPut(streamId) { StreamBuffer() }
        buffer.append(chunk, offset, length)
        while (true) {
            val packetBytes = buffer.readPacket() ?: break
            val packet = reader.read(packetBytes) ?: continue
            TransportStatus.tcpPacketsIn += 1
            packetCount++
            when (packet) {
                is Packet.Configure -> {
                    lastEncoderId = packet.encoderId
                    onConfigure(packet)
                }
                is Packet.Frame -> {
                    frameCount++
                    onFrame(packet)
                    sendFrameDone()
                }
                else -> onOther(packet)
            }
        }
    }

    private fun sendFrameDone() {
        val encoderId = lastEncoderId ?: return
        val bytes = framedWriter.write(Packet.FrameDone(encoderId))
        if (bytes.isNotEmpty()) {
            TransportOutbox.tcpQueue.enqueue(bytes)
        }
    }
}
