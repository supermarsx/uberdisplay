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
  /** `Frame` packets handed to this device's socket. */
  framesSent?: number;
  /** Smoothed time from a frame to its acknowledgement, in milliseconds. */
  ackLatencyMs?: number | null;
  keyframeRequests?: number;
  input?: InputCounters;
};

/** Input packets of one kind: received, injected, and ignored by reason. */
export type KindCounters = {
  received: number;
  applied: number;
  ignoredNotAllowed: number;
  ignoredPalm: number;
  ignoredPenInUse: number;
  ignoredDryRun: number;
  /** Touch or pen in a bar beside the picture on the device. */
  ignoredOutsidePicture?: number;
  failed: number;
};

export type InputCounters = {
  keyboard: KindCounters;
  touch: KindCounters;
  pen: KindCounters;
  mouse?: KindCounters;
  lastError?: string | null;
};

export type BarrelMode = "barrel" | "eraser" | "ignore";

/** Remote input and pen settings (`InputSettings` in pc/src-tauri/src/input_config.rs). */
export type InputSettings = {
  enableInput: boolean;
  keyboard: boolean;
  touch: boolean;
  pen: boolean;
  penPressure: boolean;
  /** Curve exponent, 0.25 to 4; 1 is linear. */
  penPressureCurve: number;
  /** Output pressure range in percent. */
  penPressureMin: number;
  penPressureMax: number;
  penTilt: boolean;
  penEraser: boolean;
  penBarrel: BarrelMode;
  palmRejection: boolean;
  palmLingerMs: number;
  /** Mouse / touchpad input (the device's Touchpad mode). */
  mouse: boolean;
  /** Pointer speed multiplier, 0.1 to 10. */
  mouseSpeed: number;
  /** Windows pointer acceleration applies; off moves by exactly the counts sent. */
  mouseAcceleration: boolean;
  /** Scroll speed multiplier, 0.1 to 10. */
  scrollSpeed: number;
  mouseSwapButtons: boolean;
};

/** A device's own input settings: a null or missing field follows the host default. */
export type InputOverrides = { [K in keyof InputSettings]?: InputSettings[K] | null };

export const fallbackInputSettings: InputSettings = {
  enableInput: true,
  keyboard: false,
  touch: false,
  pen: false,
  penPressure: true,
  penPressureCurve: 1,
  penPressureMin: 0,
  penPressureMax: 100,
  penTilt: true,
  penEraser: true,
  penBarrel: "barrel",
  palmRejection: true,
  palmLingerMs: 300,
  mouse: false,
  mouseSpeed: 1,
  mouseAcceleration: true,
  scrollSpeed: 1,
  mouseSwapButtons: false,
};

export type DisplayModeSetting = { width: number; height: number; refreshHz: number };

/** What a device reported about its screen and decoders (`DisplayCaps`, packet type 25). */
export type DisplayCaps = {
  version: number;
  currentWidth: number;
  currentHeight: number;
  currentHz: number;
  maxWidth: number;
  maxHeight: number;
  maxHz: number;
  densityDpi: number;
  /** bit 0 HDR10, bit 1 HLG, bit 2 HDR10+, bit 3 Dolby Vision. */
  hdrMask: number;
  codecs: Array<{ codecId: number; hardware: boolean; maxWidth: number; maxHeight: number; maxFpsAtMax: number }>;
  modes: Array<{ width: number; height: number; refreshHz: number }>;
};

/** The stream a session of a device would run with now. */
export type EffectiveStream = {
  codec: string;
  quality: number;
  refreshCapHz: number;
  /** What was asked for before the device's limit. */
  requestedFps?: number;
  /** The most the device reported it can take at this size and codec. */
  deviceMaxHz?: number | null;
  /** `display`, `decoder` or `identity`. */
  deviceMaxSource?: string | null;
  fpsLimitedByDevice?: boolean;
  manualMaxFps?: boolean;
  refreshAuto?: boolean;
  keyframeInterval: number;
  width: number;
  height: number;
  /** `stream`, `displayMode`, `device` or `default`. */
  sizeSource: string;
  /** `auto`, `hardware` or `software`. */
  encoder: string;
  /** The scaling mode asked for. */
  scaling?: ScalingMode;
  /** The mode in effect: fill and 1:1 run as fit until the stream can show a part of a display. */
  scalingEffective?: ScalingMode;
  allowUpscale?: boolean;
  sourceDisplayId?: string | null;
  sourceWidth?: number | null;
  sourceHeight?: number | null;
  /** The display saved for the device is not attached; this is its id. */
  sourceMissing?: string | null;
  /** The device is sent the test pattern instead of a display. */
  sourceTestPattern?: boolean;
  viewWidth?: number;
  viewHeight?: number;
  /** What the device ends up showing, in words. */
  shown?: string | null;
  scalingNote?: string | null;
};

export type ScalingMode = "fit" | "fill" | "oneToOne" | "stretch";

export const SCALING_LABELS: Record<ScalingMode, string> = {
  fit: "Fit",
  fill: "Fill",
  oneToOne: "1:1",
  stretch: "Stretch",
};

export const SCALING_HELP: Record<ScalingMode, string> = {
  fit: "The whole display, in its own proportions. Bars where the device's screen has another shape.",
  fill: "Fills the device's screen in the display's proportions; the edges of the display are cut off.",
  oneToOne: "Display pixels unscaled: a part of a larger display, or a border around a smaller one.",
  stretch: "Stretch to the device screen — distorts the picture.",
};

/** A rectangle as fractions (0 to 1) of something else. */
export type UnitRect = { left: number; top: number; width: number; height: number };

export type MappedPoint = {
  kind: "touch" | "pen";
  wireX: number;
  wireY: number;
  x: number | null;
  y: number | null;
  /** `mapped`, `clamped` or `outside`. */
  outcome: string;
  atMs: number;
};

/** `device_pointer_mapping`: where a device's touch and pen positions land. */
export type PointerMappingView = {
  displayId: string | null;
  displayName: string | null;
  /** `device`, `session`, `primary` or `stream`. */
  displaySource: string;
  missingDisplay: string | null;
  left: number;
  top: number;
  width: number;
  height: number;
  virtualOriginX: number;
  virtualOriginY: number;
  deviceWidth: number | null;
  deviceHeight: number | null;
  frameWidth: number | null;
  frameHeight: number | null;
  picture: UnitRect;
  crop: UnitRect;
  hasBars: boolean;
  /** The device sends positions relative to its picture. */
  pictureRelative?: boolean;
  notes: string[];
  recent: MappedPoint[];
};

/** `display_layout`: one display and its place on the desktop. */
export type DisplayLayout = {
  id: string;
  name: string;
  active: boolean;
  primary: boolean;
  isVirtual: boolean;
  left: number;
  top: number;
  width: number;
  height: number;
  refreshHz: number;
  rotation: number;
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
  /** An attached device that is not saved yet. Its id is `usb:<serial>`. */
  discovered?: boolean;
  /** The cable: what USB detection sees for this device. Null when it is not attached. */
  usb?: UsbPresence | null;
  /** The USB mode this device is dialed with. */
  usbMode?: UsbMode;
  /** The mode saved for this device; null follows the host default. */
  usbModeSetting?: UsbMode | null;
  /** The concrete mode behind `usbMode`: what `auto` uses now. */
  usbModeResolved?: UsbMode;
  /** This build can use `usbMode` (for `auto`: the mode it resolves to). */
  usbModeAvailable?: boolean;
  /** How that mode would reach this device, or what is missing. */
  usbModeNote?: string;
  /** The USB route in use while connected over the cable; null otherwise. */
  usbRoute?: UsbRouteView | null;
  preferredRoute?: RoutePreference;
  /** The route in use, or the one a connect would take now. Null when it cannot be dialed. */
  route?: "usb" | "wifi" | null;
  routes?: { usb: boolean; wifi: boolean; usbAttached?: boolean | null };
  /** This device's own stream settings; a null field follows the host settings. */
  streamOverrides?: StreamOverrides;
  /** This device's own input and pen settings; a null field follows the host defaults. */
  inputOverrides?: InputOverrides;
  /** The settings this device's input is handled with: its overrides over the defaults. */
  inputSettings?: InputSettings;
  penInRange?: boolean;
  /** The mode saved for this device's display; null follows what the device reports. */
  displayMode?: DisplayModeSetting | null;
  /** Names of other saved devices set to the same display. */
  displayConflicts?: string[];
  syncMode?: "shared" | "separate";
  /** The profile the host keeps for this device alone (sync mode `separate`). */
  ownProfile?: ProfileSummary | null;
  displayCaps?: DisplayCaps | null;
  streamEffective?: EffectiveStream;
  /** Where the effective stream settings exceed what the device reports. */
  streamWarnings?: string[];
};

/** `set_device_stream_overrides`: each field a value, or null to follow the host settings. */
export type StreamOverrides = {
  codec?: string | null;
  quality?: number | null;
  refreshCapHz?: number | null;
  keyframeInterval?: number | null;
  /** Automatic frame rate: the device's reported maximum. */
  refreshAuto?: boolean | null;
  /** Use `refreshCapHz` even above what the device reports. */
  manualMaxFps?: boolean | null;
  /** Stream size; both set or neither. */
  width?: number | null;
  height?: number | null;
  /** `hardware` or `software`; null is automatic. */
  encoder?: string | null;
  /** How the display is fitted to the device's screen; null follows the host setting. */
  scaling?: ScalingMode | null;
  allowUpscale?: boolean | null;
  /** The kinds of input this device is used for ("Touch + Pen"); null follows the host setting. */
  inputMode?: string | null;
};

export type UsbMode = "auto" | "adb" | "accessory" | "tether";

export const USB_MODE_LABELS: Record<string, string> = {
  auto: "Automatic",
  adb: "USB debugging bridge",
  accessory: "Direct USB accessory",
  tether: "USB tethering",
};

/** "USB debugging bridge", or for the automatic mode "Automatic (using: debugging bridge)". */
export const usbModeText = (mode?: string | null, resolved?: string | null): string => {
  const name = mode ?? "auto";
  if (name !== "auto") return USB_MODE_LABELS[name] ?? name;
  const using = USB_MODE_LABELS[resolved ?? "adb"] ?? resolved ?? "";
  return `Automatic (using: ${using.replace(/^(Direct )?USB /, "")})`;
};
export type RoutePreference = "auto" | "usb" | "wifi";

/** One attached Android device (`UsbDeviceView` in pc/src-tauri/src/usb_discovery.rs). */
export type UsbPresence = {
  serial: string;
  model?: string | null;
  product?: string | null;
  /** adb's own state: device, unauthorized, offline, no permissions, ... */
  adbState: string;
  /** ready, checking, unauthorized, offline, noPermissions, notReady, appNotInstalled, appNotRunning or notListening. */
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
  /** Also save and connect devices this host has never seen. */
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
  /** Devices on the cable adb does not list (debugging off) or found over USB tethering, not saved yet. */
  cableOnly?: CableOnlyDevice[];
  /** Every USB tethering adapter with what was heard on it. */
  tethers?: TetherPeer[];
};

/** A device under Available devices that adb does not list (`usb_cable::CableOnlyView`). */
export type CableOnlyDevice = {
  /** `cable:<serial>` or `tether:<device id>`. */
  id: string;
  serial: string | null;
  name: string;
  usbId: string | null;
  usbState: string | null;
  announcedDeviceId: string | null;
  tetherAddress: string | null;
  tetherPort: number | null;
  linkSpeedBps: number | null;
  modes: Array<{ mode: UsbMode; label: string; available: boolean; note: string }>;
  status: string;
  reachable: boolean;
};

/** One USB tethering adapter (`tether_beacon::TetherPeer`). */
export type TetherPeer = {
  interface: string;
  usbSerial: string | null;
  localAddress: string | null;
  deviceAddress: string | null;
  linkSpeedBps: number | null;
  state: "listening" | "heard" | "bindFailed" | "down";
  bindError: string | null;
  announcement: { deviceId: string; name: string; port: number; proto: number; listening: boolean } | null;
  heardAgoMs: number | null;
  rejected: number;
  category: "public" | "private" | "domain" | null;
  categoryNote: string | null;
};

/** The USB route a device is connected over right now (`devices::UsbRouteView`). */
export type UsbRouteView = {
  mode: UsbMode;
  label: string;
  /** Where the host dials: the device's address on the tethering adapter, or a loopback port. */
  address: string;
  devicePort: number;
  /** For tethering: the adapter's name and reported speed. */
  interface: string | null;
  linkSpeedBps: number | null;
};

/** "425 Mbit/s". */
export const linkSpeedText = (bps: number): string =>
  bps >= 1e9 ? `${(Math.floor(bps / 1e8) / 10).toString()} Gbit/s` : bps >= 1e6 ? `${Math.floor(bps / 1e6)} Mbit/s` : `${Math.max(1, Math.floor(bps / 1e3))} kbit/s`;

/** `available_devices`: what is detected but not added yet, and where it was looked for. */
export type AvailableDevices = {
  devices: DeviceView[];
  usb: UsbStatus;
  /** Network discovery; the full shape is `NetworkStatus` in lib/discovery.ts. */
  network: { state: string; message: string; devices?: Array<{ id: string; savedId: string | null; usbSerial: string | null }> };
};

export const fallbackUsbModes: UsbModeInfo[] = [
  { mode: "adb", label: "USB debugging bridge", available: true, note: "Needs USB debugging on the device and adb on this PC." },
  { mode: "accessory", label: "Direct USB accessory", available: false, note: "Not available in this build." },
  { mode: "tether", label: "USB tethering", available: false, note: "Not available in this build." },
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
  /** How a display is fitted to a device's screen. Fit unless set. */
  scalingMode?: ScalingMode;
  allowUpscale?: boolean;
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
  targetFps?: number;
  encoder?: string;
  keyframesSent?: number;
  captureMs?: number;
  encodeMs?: number;
};

export type InputStatus = {
  connected: boolean;
  /** The host defaults. */
  settings: InputSettings;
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

/** Whether the driver and its helper service can be used now (`driver_state.rs`). */
export type DriverReadiness = {
  state: "serviceMissing" | "serviceStopped" | "serviceDisabled" | "driverMissing" | "driverOnly" | "ready" | "unknown";
  /** `missing`, `stopped`, `changing`, `running`, `disabled` or `unknown`. */
  service: string;
  servicePipe: boolean;
  driverPipe: boolean;
  headline: string;
  explanation: string;
  /** Why a virtual display cannot be created or changed now; `null` when it can. */
  displayBlocked: string | null;
  /** Why the driver cannot be managed through the service now; `null` when it can. */
  manageBlocked: string | null;
  canInstallService: boolean;
  canStartService: boolean;
  canStopService: boolean;
};

/** Whether the app has administrator rights (`elevation.rs`). */
export type ElevationStatus = {
  elevated: boolean;
  canElevate: boolean;
  needsOtherAccount: boolean;
  uacEnabled: boolean | null;
  headline: string;
  explanation: string;
  startElevated: boolean;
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
  settings: { codec: "Automatic", quality: 80, refreshCapHz: 120, keyframeInterval: 60, inputMode: "Touch + Pen" },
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
