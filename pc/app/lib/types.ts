// Shapes of what the host backend returns (pc/src-tauri/src/app_state.rs and main.rs).

export type InputPermissions = {
  enableInput: boolean;
  touch: boolean;
  pen: boolean;
  keyboard: boolean;
};

export type DeviceState = "offline" | "connecting" | "waiting" | "connected" | "error";

export type LinkStats = {
  bytesIn: number;
  bytesOut: number;
  packetsIn: number;
  packetsOut: number;
  framesAcked: number;
  keyEvents: number;
  touchPackets: number;
  penPackets: number;
  lastInputMs?: number | null;
  queueDepth: number;
  reconnects: number;
};

/** One row of the device list (`DeviceView` in pc/src-tauri/src/devices.rs). */
export type DeviceView = {
  id: string;
  name: string;
  /** `tcp` or `usb`. */
  transport: string;
  /** Older text status: Connected, Connecting, Waiting, Offline or Error. Prefer `state`. */
  status: string;
  lastSeen?: string | null;
  inputPermissions: InputPermissions;
  address?: string | null;
  port: number;
  adbSerial?: string | null;
  targetDisplayId?: string | null;
  autoConnect: boolean;
  syncEnabled: boolean;
  lastSeenMs?: number | null;
  deviceUid?: string | null;
  reportedName?: string | null;
  model?: string | null;
  appVersion?: string | null;
  namePendingPush: boolean;
  capabilities: {
    setName: boolean;
    profileSync: boolean;
    touch: boolean;
    pen: boolean;
    keyboard: boolean;
    macroPad: boolean;
    video: boolean;
  };
  screen?: { width: number; height: number; refreshHz: number } | null;
  refreshHz?: number | null;
  state: DeviceState;
  stateReason?: string | null;
  /** `rejected`, `notListening`, `unreachable` or `lost`. */
  stateReasonCode?: string | null;
  /** The device the display stream and the single-session commands act on. */
  isActive: boolean;
  connectedSinceMs?: number | null;
  active: { display: boolean; keyboard: boolean; touch: boolean; pen: boolean };
  effectivePermissions: InputPermissions;
  input: { keysHeld: number; touchContacts: number; ownsPen: boolean };
  video?: { width: number; height: number; codec?: string | null; streaming: boolean; stats: SessionStats } | null;
  stats?: LinkStats | null;
  usbForward?: { serial: string; localPort: number; devicePort: number } | null;
  reportsIdentity: boolean;
  profile: {
    status: string;
    error?: string | null;
    deviceTimestampMs?: number | null;
    hostTimestampMs?: number | null;
    upToDate: boolean;
  };
  /** An attached tablet that is not saved yet. Its id is `usb:<serial>`. */
  discovered?: boolean;
  /** The cable: what USB detection sees for this device. Null when it is not attached. */
  usb?: UsbPresence | null;
  /** The USB mode this device is dialed with. */
  usbMode?: UsbMode;
  /** The mode saved for this device; null follows the host default. */
  usbModeSetting?: UsbMode | null;
  /** This build can use `usbMode`. False for `accessory`. */
  usbModeAvailable?: boolean;
  preferredRoute?: RoutePreference;
  /** The route in use, or the one a connect would take now. Null when it cannot be dialed. */
  route?: "usb" | "wifi" | null;
  routes?: { usb: boolean; wifi: boolean; usbAttached?: boolean | null };
  /** This device's own stream settings; a null field follows the host settings. */
  streamOverrides?: StreamOverrides;
};

/** `set_device_stream_overrides`: each field a value, or null to follow the host settings. */
export type StreamOverrides = {
  codec?: string | null;
  quality?: number | null;
  refreshCapHz?: number | null;
  keyframeInterval?: number | null;
};

export type UsbMode = "adb" | "accessory";
export type RoutePreference = "auto" | "usb" | "wifi";

/** One attached Android device (`UsbDeviceView` in pc/src-tauri/src/usb_discovery.rs). */
export type UsbPresence = {
  serial: string;
  model?: string | null;
  product?: string | null;
  /** adb's own state: device, unauthorized, offline, no permissions, ... */
  adbState: string;
  /** ready, checking, unauthorized, offline, noPermissions, notReady, appNotInstalled or appNotOpen. */
  status: string;
  /** What to do, when there is something to do. */
  message?: string | null;
  appInstalled?: boolean | null;
  appRunning?: boolean | null;
  listening?: boolean | null;
  devicePort: number;
  deviceId?: string | null;
  deviceName?: string | null;
  connected: boolean;
};

export type UsbSettings = {
  /** Connect saved auto-connect devices when they are plugged in. */
  autoConnect: boolean;
  /** Also save and connect tablets this host has never seen. */
  autoConnectNew: boolean;
  defaultMode: UsbMode;
};

export type UsbModeInfo = { mode: UsbMode; label: string; available: boolean; note: string };

/** `list_usb_devices`. */
export type UsbStatus = {
  adb: { state: "starting" | "ok" | "missing" | "error" | "off"; message?: string | null; path?: string | null };
  /** polling+notifications, polling or off. */
  watching: string;
  pollIntervalMs: number;
  devices: UsbPresence[];
  settings: UsbSettings;
  modes: UsbModeInfo[];
  staleForwardsCleared: number;
};

/** `available_devices`: what is detected but not added yet, and where it was looked for. */
export type AvailableDevices = {
  devices: DeviceView[];
  usb: UsbStatus;
  network: { state: string; message: string };
};

export const fallbackUsbModes: UsbModeInfo[] = [
  { mode: "adb", label: "USB debugging bridge", available: true, note: "Needs USB debugging on the tablet and adb on this PC." },
  { mode: "accessory", label: "Direct USB accessory", available: false, note: "Coming in a later build." },
];

/** What the status snapshot carries per device: the first fields of `DeviceView`. */
export type PairedDevice = Pick<DeviceView, "id" | "name" | "transport" | "status" | "lastSeen"> & {
  inputPermissions?: InputPermissions;
};

/** `profile_status`: the profile the host stores, without its contents. */
export type ProfileSummary = {
  revision: number;
  schemaVersion: number;
  timestampMs: number;
  sizeBytes: number;
  sourceDeviceId?: string | null;
  storedAtMs: number;
};

export type HostSettings = {
  codec: string;
  quality: number;
  refreshCapHz: number;
  keyframeInterval: number;
  inputMode: string;
};

export type AppStatus = {
  protocolVersion: number;
  driver: { installed: boolean; active: boolean };
  transport: { tcpListening: boolean; tcpConnections: number; aoapAttached: boolean };
  settings: HostSettings;
  session: { lifecycle: string };
  devices: PairedDevice[];
};

export type CodecSelection = {
  codecId: number;
  codecName: string;
  hostMask: number;
  clientMask: number;
};

export type SessionStats = {
  fps: number;
  bitrateKbps: number;
  framesSent: number;
  framesAcked: number;
  lastFrameBytes: number;
  queueDepth: number;
  dxgiTimeouts: number;
  dxgiAccessLost: number;
  dxgiFailures: number;
  dxgiLastBytes: number;
  capturePath: string;
  captureScale: string;
};

export type InputStatus = {
  connected: boolean;
  settings: InputPermissions;
  effective: InputPermissions;
  keysInjected: number;
  pointerFrames: number;
  keyboardError?: string | null;
  pointerError?: string | null;
  usb?: { serial: string; localPort: number; devicePort: number } | null;
};

export type UsbDevice = { serial: string; state: string; model?: string | null };

export type DisplayInfo = {
  id: string;
  name: string;
  active: boolean;
  primary: boolean;
  width: number;
  height: number;
  refreshHz: number;
  isVirtual: boolean;
  color?: { outputColorSpace: string; outputBitsPerColor?: number | null } | null;
};

export type HostLogEntry = {
  timestamp: number;
  message: string;
};

export type DriverManagerStatus = {
  installed: boolean;
  status: string;
  details?: { friendlyName?: string; instanceId?: string; pnpDeviceID?: string };
};

// ---- Connections -------------------------------------------------------------------------

export type ClientCodecs = {
  h265: boolean;
  av1: boolean;
  h264: boolean;
  vp9: boolean;
  evc: boolean;
  lcevc: boolean;
};

/** Everything `tcp_connect_and_configure` / `usb_connect_and_configure` need. */
export type ConnectParams = {
  transport: "wifi" | "usb";
  usbSerial: string;
  host: string;
  port: number;
  width: number;
  height: number;
  hostWidth: number;
  hostHeight: number;
  encoderId: number;
  codecs: ClientCodecs;
};

export const defaultConnectParams: ConnectParams = {
  transport: "wifi",
  usbSerial: "",
  host: "",
  port: 1445,
  width: 2560,
  height: 1600,
  hostWidth: 2560,
  hostHeight: 1600,
  encoderId: 1,
  codecs: { h265: true, av1: true, h264: true, vp9: true, evc: false, lcevc: false },
};

export const codecMask = (codecs: ClientCodecs): number => {
  let mask = 0;
  if (codecs.h264) mask |= 1 << 0;
  if (codecs.h265) mask |= 1 << 1;
  if (codecs.av1) mask |= 1 << 2;
  if (codecs.vp9) mask |= 1 << 3;
  if (codecs.evc) mask |= 1 << 5;
  if (codecs.lcevc) mask |= 1 << 6;
  return mask;
};

export const fallbackStatus: AppStatus = {
  protocolVersion: 4,
  driver: { installed: false, active: false },
  transport: { tcpListening: false, tcpConnections: 0, aoapAttached: false },
  settings: { codec: "H.264 High", quality: 80, refreshCapHz: 120, keyframeInterval: 60, inputMode: "Touch + Pen" },
  session: { lifecycle: "idle" },
  devices: [],
};

export const fallbackStats: SessionStats = {
  fps: 0,
  bitrateKbps: 0,
  framesSent: 0,
  framesAcked: 0,
  lastFrameBytes: 0,
  queueDepth: 0,
  dxgiTimeouts: 0,
  dxgiAccessLost: 0,
  dxgiFailures: 0,
  dxgiLastBytes: 0,
  capturePath: "Unknown",
  captureScale: "Unknown",
};
