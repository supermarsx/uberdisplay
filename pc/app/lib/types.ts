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
};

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
