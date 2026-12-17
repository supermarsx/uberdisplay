package com.supermarsx.uberdisplay.transport;

import java.io.IOException;
import java.io.InputStream;
import java.util.Objects;

/**
 * Adapts whole Android Open Accessory transfers to a framed byte-stream reader.
 * Reading into a buffer smaller than a USB transfer can discard its remainder,
 * so only this class reads the accessory and all underlying reads use 16 KiB.
 *
 * The caller owns the accessory descriptor and must close it on detach. This
 * stream owns its input wrapper, and supports one reader at a time.
 */
final class AoapTransferInputStream extends InputStream {
    static final int MAX_TRANSFER_BYTES = 16 * 1024;

    private final InputStream accessory;
    private final byte[] transfer = new byte[MAX_TRANSFER_BYTES];
    private int position;
    private int limit;
    private boolean eof;
    private volatile boolean closed;

    AoapTransferInputStream(InputStream accessory) {
        this.accessory = Objects.requireNonNull(accessory, "accessory");
    }

    private boolean refill() throws IOException {
        if (closed) throw new IOException("USB accessory input is closed");
        if (position < limit) return true;
        if (eof) return false;
        int count = accessory.read(transfer, 0, transfer.length);
        if (count < 0) {
            eof = true;
            return false;
        }
        if (count == 0 || count > transfer.length) {
            throw new IOException("Invalid USB accessory transfer length");
        }
        position = 0;
        limit = count;
        return true;
    }

    @Override
    public int read() throws IOException {
        return refill() ? transfer[position++] & 0xFF : -1;
    }

    @Override
    public int read(byte[] output, int offset, int length) throws IOException {
        Objects.requireNonNull(output, "output");
        if (offset < 0 || length < 0 || offset > output.length - length) {
            throw new IndexOutOfBoundsException();
        }
        if (length == 0) return 0;
        if (!refill()) return -1;
        int count = Math.min(length, limit - position);
        System.arraycopy(transfer, position, output, offset, count);
        position += count;
        return count;
    }

    @Override
    public synchronized void close() throws IOException {
        if (!closed) {
            closed = true;
            accessory.close();
        }
    }
}
