package com.supermarsx.uberdisplay.transport;

import java.io.Closeable;
import java.io.IOException;

/** Single accessory lifecycle; all methods are called by one foreground owner thread. */
final class AoapSessionGate<A, L extends Closeable> implements Closeable {
    enum Status { UNAVAILABLE, AWAITING_PERMISSION, OPEN }

    interface Backend<A, L> {
        boolean attached(A accessory);
        boolean hasPermission(A accessory);
        void requestPermission(A accessory, long token);
        L open(A accessory) throws IOException;
    }

    private final Backend<A, L> backend;
    private A selected;
    private L link;
    private long sequence;
    private long pending;

    AoapSessionGate(Backend<A, L> backend) {
        this.backend = backend;
    }

    Status connectFromUser(A accessory) throws IOException {
        if (accessory == null || !backend.attached(accessory)) {
            close();
            return Status.UNAVAILABLE;
        }
        if (accessory.equals(selected)) {
            if (link != null) return Status.OPEN;
            if (pending != 0) return Status.AWAITING_PERMISSION;
        }
        close();
        selected = accessory;
        if (backend.hasPermission(accessory)) return openSelected();
        pending = ++sequence;
        try {
            backend.requestPermission(accessory, pending);
        } catch (RuntimeException error) {
            clearSelection();
            throw error;
        }
        return Status.AWAITING_PERMISSION;
    }

    /** The callback only wakes the coordinator. The OS is the permission authority. */
    Status permissionResult(long token) throws IOException {
        if (token == 0 || token != pending) return null;
        pending = 0;
        return openSelected();
    }

    private Status openSelected() throws IOException {
        A accessory = selected;
        try {
            if (backend.attached(accessory) && backend.hasPermission(accessory)) {
                L opened = backend.open(accessory);
                if (opened != null) {
                    link = opened;
                    return Status.OPEN;
                }
            }
            return Status.UNAVAILABLE;
        } finally {
            if (link == null) clearSelection();
        }
    }

    L current() {
        return link;
    }

    boolean detached(A accessory) throws IOException {
        if (accessory == null || !accessory.equals(selected)) return false;
        close();
        return true;
    }

    private void clearSelection() {
        selected = null;
        pending = 0;
    }

    @Override public void close() throws IOException {
        L previous = link;
        link = null;
        clearSelection();
        if (previous != null) previous.close();
    }
}
