package com.supermarsx.uberdisplay.transport;

import android.app.PendingIntent;
import android.content.BroadcastReceiver;
import android.content.Context;
import android.content.Intent;
import android.content.IntentFilter;
import android.hardware.usb.UsbAccessory;
import android.hardware.usb.UsbManager;
import android.net.Uri;
import android.os.Build;
import android.os.ParcelFileDescriptor;

import java.io.Closeable;
import java.io.FileInputStream;
import java.io.FileOutputStream;
import java.io.IOException;
import java.util.UUID;

/**
 * Android accessory owner: permission, open and detach for one accessory at a
 * time. Instantiate, call and close on one thread (AccessoryLink uses the main
 * thread). Perform reads and writes on worker threads.
 */
final class AndroidAoapSession implements Closeable {
    interface Listener {
        void onState(AoapSessionGate.Status status);
        void onError(Exception error);
    }

    static final class Link implements Closeable {
        private final ParcelFileDescriptor descriptor;
        final AoapTransferInputStream input;
        final FileOutputStream output;
        final BoundedHostWire wire;

        Link(ParcelFileDescriptor descriptor) {
            this.descriptor = descriptor;
            input = new AoapTransferInputStream(new FileInputStream(descriptor.getFileDescriptor()));
            output = new FileOutputStream(descriptor.getFileDescriptor());
            wire = new BoundedHostWire(input, output);
        }

        // The PFD owns the supplied FileDescriptor. Closing the accessory on
        // detach shuts down the endpoint; no read/write is performed here.
        @Override public void close() throws IOException {
            try {
                descriptor.close();
            } finally {
                try {
                    input.close();
                } finally {
                    output.close();
                }
            }
        }
    }

    private final Context context;
    private final UsbManager usb;
    private final Listener listener;
    private final String action;
    private final AoapSessionGate<UsbAccessory, Link> gate;
    private boolean closed;

    AndroidAoapSession(Context context, Listener listener) {
        this.context = context.getApplicationContext();
        this.usb = (UsbManager) this.context.getSystemService(Context.USB_SERVICE);
        this.listener = listener;
        action = this.context.getPackageName() + ".USB_PERMISSION." + UUID.randomUUID();
        gate = new AoapSessionGate<>(new AoapSessionGate.Backend<UsbAccessory, Link>() {
            @Override public boolean attached(UsbAccessory requested) {
                if (usb == null || requested == null) return false;
                UsbAccessory[] current = usb.getAccessoryList();
                if (current == null) return false;
                for (UsbAccessory accessory : current) {
                    if (requested.equals(accessory)) return true;
                }
                return false;
            }

            @Override public boolean hasPermission(UsbAccessory accessory) {
                return usb != null && usb.hasPermission(accessory);
            }

            @Override public void requestPermission(UsbAccessory accessory, long token) {
                Intent callback = new Intent(action).setPackage(AndroidAoapSession.this.context.getPackageName());
                callback.putExtra("session_token", token);
                // PendingIntent identity ignores extras. Give each attempt its own identity.
                callback.setData(Uri.parse("uberdisplay-usb:" + token));
                PendingIntent permission = PendingIntent.getBroadcast(AndroidAoapSession.this.context, 0,
                        callback, PendingIntent.FLAG_IMMUTABLE | PendingIntent.FLAG_ONE_SHOT);
                usb.requestPermission(accessory, permission);
            }

            @Override public Link open(UsbAccessory accessory) throws IOException {
                ParcelFileDescriptor descriptor = usb.openAccessory(accessory);
                if (descriptor == null) return null;
                try {
                    return new Link(descriptor);
                } catch (RuntimeException error) {
                    try {
                        descriptor.close();
                    } catch (IOException closeError) {
                        error.addSuppressed(closeError);
                    }
                    throw error;
                }
            }
        });
        IntentFilter permissionFilter = new IntentFilter(action);
        permissionFilter.addDataScheme("uberdisplay-usb");
        register(permissionReceiver, permissionFilter);
        try {
            register(detachReceiver, new IntentFilter(UsbManager.ACTION_USB_ACCESSORY_DETACHED));
        } catch (RuntimeException error) {
            this.context.unregisterReceiver(permissionReceiver);
            throw error;
        }
    }

    private void register(BroadcastReceiver receiver, IntentFilter filter) {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
            context.registerReceiver(receiver, filter, Context.RECEIVER_NOT_EXPORTED);
        } else {
            context.registerReceiver(receiver, filter);
        }
    }

    void connectFromUser(UsbAccessory accessory) {
        if (closed) return;
        try {
            listener.onState(gate.connectFromUser(matchesProfile(accessory) ? accessory : null));
        } catch (IOException | RuntimeException error) {
            listener.onError(error);
        }
    }

    Link current() {
        return gate.current();
    }

    /** Same match as res/xml/aoap_accessory.xml: manufacturer and model, any version. */
    static boolean matchesProfile(UsbAccessory accessory) {
        return accessory != null && "UberDisplay".equals(accessory.getManufacturer())
                && "AOAP".equals(accessory.getModel());
    }

    private final BroadcastReceiver permissionReceiver = new BroadcastReceiver() {
        @Override public void onReceive(Context ignored, Intent intent) {
            if (closed || !action.equals(intent.getAction())) return;
            try {
                AoapSessionGate.Status status = gate.permissionResult(intent.getLongExtra("session_token", 0));
                if (status != null) listener.onState(status);
            } catch (IOException | RuntimeException error) {
                listener.onError(error);
            }
        }
    };

    private final BroadcastReceiver detachReceiver = new BroadcastReceiver() {
        @Override public void onReceive(Context ignored, Intent intent) {
            if (closed || !UsbManager.ACTION_USB_ACCESSORY_DETACHED.equals(intent.getAction())) return;
            try {
                if (gate.detached(readAccessory(intent))) {
                    listener.onState(AoapSessionGate.Status.UNAVAILABLE);
                }
            } catch (IOException | RuntimeException error) {
                listener.onError(error);
            }
        }
    };

    @SuppressWarnings("deprecation") // Typed Parcelable extras are API 33+.
    private static UsbAccessory readAccessory(Intent intent) {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
            return intent.getParcelableExtra(UsbManager.EXTRA_ACCESSORY, UsbAccessory.class);
        }
        return intent.getParcelableExtra(UsbManager.EXTRA_ACCESSORY);
    }

    @Override public void close() throws IOException {
        if (closed) return;
        closed = true;
        try {
            gate.close();
        } finally {
            try {
                context.unregisterReceiver(permissionReceiver);
            } finally {
                context.unregisterReceiver(detachReceiver);
            }
        }
    }
}
