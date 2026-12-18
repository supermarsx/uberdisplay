package com.supermarsx.uberdisplay.transport;

import static org.junit.Assert.*;

import java.io.ByteArrayInputStream;
import java.io.ByteArrayOutputStream;
import java.io.EOFException;
import java.io.IOException;
import java.io.InputStream;
import java.nio.charset.StandardCharsets;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.List;
import org.junit.Test;

public class BoundedHostWireTest {
    private static final byte[] HELLO = "KELOCUBE_MIRR_004\0".getBytes(StandardCharsets.US_ASCII);

    @Test public void decodesSplitHeaderAndMultiplePacketsWithShortReads() throws IOException {
        byte[] bodies = bytes(4, 0, 0, 0, 3, 5, 6, 7, 2, 0, 0, 0, 1, 9);
        byte[] input = join(HELLO, chunk(Arrays.copyOfRange(bodies, 0, 2)),
                chunk(Arrays.copyOfRange(bodies, 2, 6)), chunk(Arrays.copyOfRange(bodies, 6, bodies.length)));
        List<byte[]> got = new ArrayList<>();
        ByteArrayInputStream fragmented = new ByteArrayInputStream(input) {
            @Override public int read(byte[] b, int offset, int count) {
                return super.read(b, offset, Math.min(1, count));
            }
        };
        BoundedHostWire wire = new BoundedHostWire(fragmented, new ByteArrayOutputStream());
        wire.receive(got::add);
        assertEquals(2, got.size());
        assertArrayEquals(bytes(3, 5, 6, 7), got.get(0));
        assertArrayEquals(bytes(1, 9), got.get(1));
        assertThrows(IOException.class, () -> wire.receive(got::add));
    }

    @Test public void reconstructsFrameLargerThanUsbTransferWithCorrectContent() throws IOException {
        byte[] body = new byte[80_000];
        for (int i = 0; i < body.length; i++) body[i] = (byte) i;
        byte[] p = join(bytes(0x80, 0x38, 0x01, 0), body);
        byte[] stream = join(HELLO, chunk(Arrays.copyOfRange(p, 0, 65535)),
                chunk(Arrays.copyOfRange(p, 65535, p.length)));
        byte[][] transfers = new byte[(stream.length + 16383) / 16384][];
        for (int i = 0; i < transfers.length; i++) {
            transfers[i] = Arrays.copyOfRange(stream, i * 16384, Math.min((i + 1) * 16384, stream.length));
        }
        InputStream accessory = new InputStream() {
            int cursor;
            @Override public int read() {
                throw new AssertionError("Raw USB reads must request full transfer capacity");
            }
            @Override public int read(byte[] b, int offset, int count) {
                assertEquals(16384, count);
                if (cursor >= transfers.length) return -1;
                byte[] transfer = transfers[cursor++];
                System.arraycopy(transfer, 0, b, offset, transfer.length);
                return transfer.length;
            }
        };
        List<byte[]> got = new ArrayList<>();
        new BoundedHostWire(new AoapTransferInputStream(accessory), new ByteArrayOutputStream()).receive(got::add);
        assertEquals(1, got.size());
        assertArrayEquals(body, got.get(0));
    }

    @Test public void rejectsWrongGreetingChannelAndEmptyChunk() {
        for (byte[] input : new byte[][] {
                bytes(1), join(HELLO, bytes(1, 1, 0, 0)), join(HELLO, bytes(0, 0, 0))
        }) {
            assertThrows(IOException.class, () -> read(input));
        }
    }

    @Test public void rejectsOversizeZeroAndTruncatedPackets() {
        for (byte[] sizes : new byte[][] { bytes(1, 0, 128, 0), bytes(0, 0, 0, 0), bytes(0xff, 0xff, 0xff, 0xff) }) {
            Exception error = assertThrows(IOException.class, () -> read(join(HELLO, chunk(sizes))));
            assertEquals("Host packet exceeds framing bounds", error.getMessage());
        }
        for (byte[] input : new byte[][] {
                join(HELLO, bytes(0, 1)), join(HELLO, chunk(bytes(5))),
                join(HELLO, chunk(bytes(5, 0, 0, 0, 7))),
                join(HELLO, bytes(0, 4, 0, 1, 0))
        }) {
            assertThrows(EOFException.class, () -> read(input));
        }
    }

    @Test public void acknowledgementBytesStayOnTheirOwningSession() throws IOException {
        ByteArrayOutputStream one = new ByteArrayOutputStream();
        ByteArrayOutputStream two = new ByteArrayOutputStream();
        BoundedHostWire first = new BoundedHostWire(new ByteArrayInputStream(HELLO), one);
        BoundedHostWire second = new BoundedHostWire(new ByteArrayInputStream(HELLO), two);
        first.sendFrameDone(0x89abcdef);
        assertEquals(0, two.size());
        assertArrayEquals(bytes(0, 9, 0, 5, 0, 0, 0, 4, 0xef, 0xcd, 0xab, 0x89), one.toByteArray());
        second.sendFrameDone(42);
        assertEquals(12, one.size());
        assertArrayEquals(bytes(0, 9, 0, 5, 0, 0, 0, 4, 42, 0, 0, 0), two.toByteArray());
    }

    private static void read(byte[] bytes) throws IOException {
        new BoundedHostWire(new ByteArrayInputStream(bytes), new ByteArrayOutputStream())
                .receive(unexpected -> fail("invalid input must not deliver packets"));
    }

    private static byte[] chunk(byte[] body) {
        return join(bytes(0, body.length, body.length >>> 8), body);
    }

    private static byte[] bytes(int... words) {
        byte[] data = new byte[words.length];
        for (int i = 0; i < words.length; i++) data[i] = (byte) words[i];
        return data;
    }

    private static byte[] join(byte[]... parts) {
        ByteArrayOutputStream result = new ByteArrayOutputStream();
        for (byte[] part : parts) result.write(part, 0, part.length);
        return result.toByteArray();
    }
}
