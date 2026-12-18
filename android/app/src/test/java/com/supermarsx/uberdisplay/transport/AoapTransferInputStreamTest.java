package com.supermarsx.uberdisplay.transport;

import static org.junit.Assert.assertArrayEquals;
import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertThrows;

import java.io.ByteArrayOutputStream;
import java.io.IOException;
import java.io.InputStream;
import org.junit.Test;

public class AoapTransferInputStreamTest {
    private static final class TransferSource extends InputStream {
        private final byte[][] transfers;
        private int index;
        private int reads;
        private int closes;

        TransferSource(byte[]... transfers) {
            this.transfers = transfers;
        }

        @Override
        public int read() {
            throw new AssertionError("A one-byte USB read would discard transfer bytes");
        }

        @Override
        public int read(byte[] output, int offset, int length) {
            assertEquals(AoapTransferInputStream.MAX_TRANSFER_BYTES, length);
            reads++;
            if (index == transfers.length) return -1;
            byte[] transfer = transfers[index++];
            System.arraycopy(transfer, 0, output, offset, transfer.length);
            return transfer.length;
        }

        @Override
        public void close() {
            closes++;
        }
    }

    @Test
    public void preservesCompleteTransfersAcrossSmallFramingReads() throws IOException {
        byte[] full = new byte[AoapTransferInputStream.MAX_TRANSFER_BYTES];
        for (int i = 0; i < full.length; i++) full[i] = (byte) i;
        byte[] last = { -1, 0, 7 };
        TransferSource source = new TransferSource(full, last);
        ByteArrayOutputStream received = new ByteArrayOutputStream();
        try (AoapTransferInputStream input = new AoapTransferInputStream(source)) {
            byte[] output = new byte[4098];
            int count;
            while ((count = input.read(output, 1, 4096)) != -1) {
                received.write(output, 1, count);
            }
            assertEquals(-1, input.read());
        }
        byte[] expected = new byte[full.length + last.length];
        System.arraycopy(full, 0, expected, 0, full.length);
        System.arraycopy(last, 0, expected, full.length, last.length);
        assertArrayEquals(expected, received.toByteArray());
        assertEquals(3, source.reads);
        assertEquals(1, source.closes);
    }

    @Test
    public void supportsHeaderReadsAndDoesNotReadOnEmptyRequests() throws IOException {
        TransferSource source = new TransferSource(new byte[] { (byte) 0xFF, 0x12 });
        try (AoapTransferInputStream input = new AoapTransferInputStream(source)) {
            assertEquals(0, input.read(new byte[0], 0, 0));
            assertEquals(0, source.reads);
            assertEquals(255, input.read());
            assertEquals(18, input.read());
            assertEquals(1, source.reads);
            assertEquals(-1, input.read());
        }
    }

    @Test
    public void closeIsIdempotentAndDiscardsPendingTransfer() throws IOException {
        TransferSource source = new TransferSource(new byte[] { 1, 2 });
        AoapTransferInputStream input = new AoapTransferInputStream(source);
        assertEquals(1, input.read());
        input.close();
        input.close();
        assertThrows(IOException.class, input::read);
        assertEquals(1, source.closes);
    }

    @Test
    public void rejectsZeroProgressWithoutRetryingTheDevice() {
        TransferSource source = new TransferSource(new byte[0]);
        try (AoapTransferInputStream input = new AoapTransferInputStream(source)) {
            assertThrows(IOException.class, input::read);
            assertEquals(1, source.reads);
        } catch (IOException unexpectedCloseFailure) {
            throw new AssertionError(unexpectedCloseFailure);
        }
    }
}
