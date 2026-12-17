package com.supermarsx.uberdisplay.transport

import com.supermarsx.uberdisplay.media.DecoderController
import com.supermarsx.uberdisplay.protocol.CodecConstants
import com.supermarsx.uberdisplay.protocol.Packet
import com.supermarsx.uberdisplay.protocol.ProtocolDataTypes
import com.supermarsx.uberdisplay.protocol.SimplePacketReader
import java.io.IOException

/**
 * Video-only bridge for one explicitly opened USB link. The foreground owner
 * binds a dedicated decoder to its surface before starting this worker and
 * owns decoder and link shutdown. This bypasses the legacy TCP packet loop
 * and its global acknowledgement queue.
 */
internal class AoapVideoSession(
    private val wire: BoundedHostWire,
    admittedCodecs: Set<Int>,
    private val configure: (Packet.Configure) -> Unit,
    private val dispatchFrame: (Packet.Frame) -> Boolean
) {
    private val codecs = admittedCodecs.toSet()
    private val reader = SimplePacketReader()
    private var encoderId: Int? = null

    /** Run on the link's single I/O worker; propagates invalid framing or link failure. */
    @Throws(IOException::class)
    fun receive() {
        wire.receive { bytes ->
            when (bytes[0].toInt()) {
                ProtocolDataTypes.CONFIGURE -> {
                    if (bytes.size !in CONFIG_LENGTHS) throw IOException("Invalid USB video configuration length")
                    val packet = reader.read(bytes) as? Packet.Configure
                        ?: throw IOException("Invalid USB video configuration")
                    val codec = packet.codecId ?: CodecConstants.CODEC_ID_H264
                    if (codec !in codecs || !validDimensions(packet.width, packet.height) ||
                        !validDimensions(packet.hostWidth, packet.hostHeight)) {
                        throw IOException("Unsupported USB video configuration")
                    }
                    configure(packet)
                    encoderId = packet.encoderId
                }
                ProtocolDataTypes.FRAME -> {
                    val activeEncoder = encoderId ?: throw IOException("USB frame before configuration")
                    val frame = reader.read(bytes) as? Packet.Frame ?: throw IOException("Invalid USB frame header")
                    if (frame.data.isEmpty() || frame.timestamp100ns?.let { it < 0 } == true) {
                        throw IOException("Invalid USB frame data or timestamp")
                    }
                    // Receipt at the decoder callback is not the same as
                    // MediaCodec accepting, decoding, or displaying a picture.
                    if (dispatchFrame(frame)) wire.sendFrameDone(activeEncoder)
                }
                // Other messages aren't video and must never manufacture frame ACKs.
                else -> Unit
            }
        }
    }

    companion object {
        private val CONFIG_LENGTHS = setOf(13, 21, 25)

        private fun validDimensions(width: Int, height: Int): Boolean =
            width in 1..8192 && height in 1..8192 && width.toLong() * height <= 8192L * 4320

        /** The caller must pass a USB-session decoder, not AppServices' shared TCP decoder. */
        fun forLink(
            link: AndroidAoapSession.Link,
            decoder: DecoderController,
            admittedCodecs: Set<Int>
        ): AoapVideoSession = AoapVideoSession(link.wire, admittedCodecs, decoder::onConfigure) { frame ->
            if (!decoder.getStatus().decoderStarted) {
                false
            } else {
                decoder.onFrame(frame.data, frame.timestamp100ns)
                true
            }
        }
    }
}
