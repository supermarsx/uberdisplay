package com.supermarsx.uberdisplay.transport;

import static org.junit.Assert.*;
import static com.supermarsx.uberdisplay.transport.AoapSessionGate.Status.*;

import java.io.Closeable;
import java.io.IOException;
import org.junit.Test;

public class AoapSessionGateTest {
    private static final class Link implements Closeable {
        int closes;
        @Override public void close() {
            closes++;
        }
    }

    private static final class Fake implements AoapSessionGate.Backend<String, Link> {
        String attached = "tablet";
        boolean allowed;
        boolean failOpen;
        int requests;
        int opens;
        long token;
        Link last;

        @Override public boolean attached(String accessory) { return accessory.equals(attached); }
        @Override public boolean hasPermission(String accessory) { return allowed; }
        @Override public void requestPermission(String accessory, long token) {
            requests++;
            this.token = token;
        }
        @Override public Link open(String accessory) throws IOException {
            opens++;
            if (failOpen) throw new IOException("unavailable");
            return last = new Link();
        }
    }

    @Test public void opensOnlyAfterExplicitRequestAndOsPermission() throws IOException {
        Fake fake = new Fake();
        AoapSessionGate<String, Link> gate = new AoapSessionGate<>(fake);
        assertNull(gate.permissionResult(1));
        assertEquals(0, fake.opens);
        assertEquals(AWAITING_PERMISSION, gate.connectFromUser("tablet"));
        assertEquals(AWAITING_PERMISSION, gate.connectFromUser("tablet"));
        assertEquals(1, fake.requests);
        assertNull(gate.permissionResult(fake.token + 1));
        fake.allowed = true;
        assertEquals(OPEN, gate.permissionResult(fake.token));
        assertSame(fake.last, gate.current());
        assertNull(gate.permissionResult(fake.token));
        assertEquals(1, fake.opens);
        gate.close();
    }

    @Test public void denialDoesNotOpenOrRecycleToken() throws IOException {
        Fake fake = new Fake();
        AoapSessionGate<String, Link> gate = new AoapSessionGate<>(fake);
        assertEquals(AWAITING_PERMISSION, gate.connectFromUser("tablet"));
        long first = fake.token;
        assertEquals(UNAVAILABLE, gate.permissionResult(first));
        assertNull(gate.current());
        assertEquals(0, fake.opens);
        assertEquals(AWAITING_PERMISSION, gate.connectFromUser("tablet"));
        assertNotEquals(first, fake.token);
        fake.allowed = true;
        assertNull(gate.permissionResult(first));
        assertEquals(OPEN, gate.permissionResult(fake.token));
        gate.close();
    }

    @Test public void detachWhilePermissionIsPendingCannotOpenReattachedDevice() throws IOException {
        Fake fake = new Fake();
        AoapSessionGate<String, Link> gate = new AoapSessionGate<>(fake);
        gate.connectFromUser("tablet");
        long old = fake.token;
        assertFalse(gate.detached("other"));
        assertTrue(gate.detached("tablet"));
        fake.allowed = true;
        assertNull(gate.permissionResult(old));
        assertEquals(0, fake.opens);
        assertEquals(OPEN, gate.connectFromUser("tablet"));
        Link open = gate.current();
        assertTrue(gate.detached("tablet"));
        assertEquals(1, open.closes);
        assertNull(gate.current());
        gate.close();
        assertEquals(1, open.closes);
    }

    @Test public void unplugBetweenRequestAndCallbackCannotOpen() throws IOException {
        Fake fake = new Fake();
        AoapSessionGate<String, Link> gate = new AoapSessionGate<>(fake);
        gate.connectFromUser("tablet");
        fake.attached = null;
        fake.allowed = true;
        assertEquals(UNAVAILABLE, gate.permissionResult(fake.token));
        assertEquals(0, fake.opens);
        assertNull(gate.current());
    }

    @Test public void closeCancelsPendingAndOpenFailureAllowsNewUserAttempt() throws IOException {
        Fake fake = new Fake();
        AoapSessionGate<String, Link> gate = new AoapSessionGate<>(fake);
        gate.connectFromUser("tablet");
        gate.close();
        fake.allowed = true;
        assertNull(gate.permissionResult(fake.token));
        fake.failOpen = true;
        assertThrows(IOException.class, () -> gate.connectFromUser("tablet"));
        assertNull(gate.current());
        fake.failOpen = false;
        assertEquals(OPEN, gate.connectFromUser("tablet"));
        gate.close();
    }
}
