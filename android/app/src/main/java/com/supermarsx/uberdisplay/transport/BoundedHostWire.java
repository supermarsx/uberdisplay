package com.supermarsx.uberdisplay.transport;

import java.io.EOFException;
import java.io.IOException;
import java.io.InputStream;
import java.io.OutputStream;
import java.nio.charset.StandardCharsets;
import java.util.Objects;

/**
 * Version 004 host framing over one byte-stream session. Intended for the
 * opt-in USB path; does not change legacy TCP. The link owner handles closing,
 * cancellation, I/O deadlines, and application packet validation.
 */
final class BoundedHostWire {
    static final int MAX_PACKET_BYTES = 8 * 1024 * 1024;
    private static final byte[] HELLO = "KELOCUBE_MIRR_004\0".getBytes(StandardCharsets.US_ASCII);
    private final InputStream input;
    private final OutputStream output;
    private boolean receiveStarted;

    interface PacketSink {
        void onPacket(byte[] packet) throws IOException;
    }

    BoundedHostWire(InputStream input, OutputStream output) {
        this.input = Objects.requireNonNull(input);
        this.output = Objects.requireNonNull(output);
    }

    /** Single reader; a new connection requires a new instance. */
    void receive(PacketSink sink) throws IOException {
        Objects.requireNonNull(sink);
        if (receiveStarted) throw new IOException("Host stream was already read");
        receiveStarted = true;
        for (byte target : HELLO) {
            if (readByte() != (target & 0xFF)) throw new IOException("Unsupported host greeting");
        }

        byte[] size = new byte[4];
        int sizeRead = 0;
        byte[] body = null;
        int bodyRead = 0;
        for (;;) {
            int channel = input.read();
            if (channel < 0) {
                if (sizeRead != 0 || body != null) throw new EOFException("Incomplete host packet");
                return;
            }
            if (channel != 0) throw new IOException("Unsupported host channel");
            int remaining = readByte() | (readByte() << 8);
            if (remaining == 0) throw new IOException("Empty host chunk");
            while (remaining > 0) {
                if (body == null) {
                    int count = Math.min(remaining, size.length - sizeRead);
                    readExact(size, sizeRead, count);
                    sizeRead += count;
                    remaining -= count;
                    if (sizeRead == size.length) {
                        int length = (size[0] & 0xFF) | ((size[1] & 0xFF) << 8)
                                | ((size[2] & 0xFF) << 16) | ((size[3] & 0xFF) << 24);
                        if (length <= 0 || length > MAX_PACKET_BYTES) {
                            throw new IOException("Host packet exceeds framing bounds");
                        }
                        body = new byte[length];
                        bodyRead = 0;
                        sizeRead = 0;
                    }
                } else {
                    int count = Math.min(remaining, body.length - bodyRead);
                    readExact(body, bodyRead, count);
                    bodyRead += count;
                    remaining -= count;
                    if (bodyRead == body.length) {
                        byte[] packet = body;
                        body = null;
                        sink.onPacket(packet);
                    }
                }
            }
        }
    }

    /** FrameDone is sent only when the caller reaches its selected acknowledgement point. */
    synchronized void sendFrameDone(int encoderId) throws IOException {
        // Outer stream ID and u16 size, inner u32 size, kind, i32 encoder ID.
        output.write(new byte[] {
                0, 9, 0, 5, 0, 0, 0, 4,
                (byte) encoderId, (byte) (encoderId >>> 8),
                (byte) (encoderId >>> 16), (byte) (encoderId >>> 24)
        });
        output.flush();
    }

    private int readByte() throws IOException {
        int value = input.read();
        if (value < 0) throw new EOFException("Incomplete host framing");
        return value;
    }

    private void readExact(byte[] out, int offset, int count) throws IOException {
        while (count > 0) {
            int n = input.read(out, offset, count);
            if (n < 0) throw new EOFException("Incomplete host framing");
            if (n == 0 || n > count) throw new IOException("Invalid host stream read");
            offset += n;
            count -= n;
        }
    }
}
