// Network discovery and QR pairing: the shapes of pc/src-tauri/src/net_discovery.rs and
// pc/src-tauri/src/pairing.rs, and the small signals that open the pairing dialog and the
// first-run guide from anywhere in the app.

/** `get_network_settings` / `set_network_settings`. */
export type NetworkSettings = {
  /** "Find devices on the network automatically". Off until switched on. */
  enabled: boolean;
  /** Connect a saved device when it is found on the network. */
  autoConnectSaved: boolean;
};

/** One device found on the network (`NetworkDeviceView`). */
export type NetworkDevice = {
  /** `net:<device id>`. */
  id: string;
  deviceId: string;
  name: string;
  model: string | null;
  appVersion: string | null;
  proto: number;
  address: string;
  addresses: string[];
  port: number;
  firstSeenMs: number;
  lastSeenMs: number;
  /** The same device is attached over USB with this adb serial. */
  usbSerial: string | null;
  /** The saved device this is; such entries are not offered again. */
  savedId: string | null;
};

/** `network` of `available_devices`. */
export type NetworkStatus = {
  state: "off" | "starting" | "browsing" | "error" | string;
  message: string;
  settings?: NetworkSettings;
  sinceMs?: number | null;
  interfaces?: Array<{ name: string; addresses: string[] }>;
  devices?: NetworkDevice[];
  rejected?: number;
};

export type PairingPhase = "waiting" | "paired" | "connecting" | "connected" | "connectFailed" | "locked" | "closed";

/** `pairing_start` / `pairing_status`. */
export type PairingStatus = {
  active: boolean;
  phase: PairingPhase;
  deviceName?: string;
  deviceId?: string | null;
  reason?: string;
  link: string;
  qr: { size: number; path: string } | null;
  expiresAt: number;
  expiresInSeconds: number;
  port: number;
  addresses: string[];
  failedAttempts: number;
  maxFailedAttempts: number;
  hostName: string;
};

const PAIR_EVENT = "uberdisplay:pair";
const GUIDE_EVENT = "uberdisplay:guide";
/** Set once the first-run guide was finished or skipped. */
export const GUIDE_DONE_KEY = "uberdisplay.guideDone";

export const openPairDialog = () => window.dispatchEvent(new Event(PAIR_EVENT));
export const openGuide = () => window.dispatchEvent(new Event(GUIDE_EVENT));

export function onOpenPairDialog(handler: () => void): () => void {
  window.addEventListener(PAIR_EVENT, handler);
  return () => window.removeEventListener(PAIR_EVENT, handler);
}

export function onOpenGuide(handler: () => void): () => void {
  window.addEventListener(GUIDE_EVENT, handler);
  return () => window.removeEventListener(GUIDE_EVENT, handler);
}

/** "12 seconds ago", for when a device was last heard on the network. */
export function agoText(ms: number, now: number): string {
  const seconds = Math.max(0, Math.round((now - ms) / 1000));
  if (seconds < 5) {
    return "just now";
  }
  if (seconds < 90) {
    return `${seconds} seconds ago`;
  }
  const minutes = Math.round(seconds / 60);
  return minutes < 90 ? `${minutes} minutes ago` : `${Math.round(minutes / 60)} hours ago`;
}
