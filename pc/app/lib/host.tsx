"use client";

// One shared view of the host backend for every page: status, live stats, input status and
// the device list. Pages keep their own forms and call Tauri commands themselves; this only
// stops each page polling on its own, and keeps the title bar's indicator current.

import { createContext, useCallback, useContext, useEffect, useMemo, useRef, useState } from "react";
import { invoke, isTauri } from "./tauri";
import {
  codecMask,
  fallbackStats,
  fallbackStatus,
  type AppStatus,
  type CodecSelection,
  type ConnectParams,
  type DeviceView,
  type InputStatus,
  type SessionStats,
} from "./types";

export type BackendState = "loading" | "online" | "offline";

type HostContextValue = {
  /** loading until the first answer; offline when the backend cannot be reached. */
  backend: BackendState;
  status: AppStatus;
  stats: SessionStats;
  inputStatus: InputStatus | null;
  /** `std::env::consts::OS` of the host: windows, linux, macos, or unknown. */
  platform: string;
  /** Every saved device with its live state (`list_devices`, kept fresh by `devices-changed`). */
  devices: DeviceView[];
  /** Device commands resolve to the fresh list; hand it here. */
  setDevices: (devices: DeviceView[]) => void;
  /** Devices with a live link right now. */
  connectedDevices: DeviceView[];
  /** The device the display stream and the single-session commands act on. */
  activeDevice: DeviceView | null;
  /** True when the active device is connected (what `input_status.connected` reports). */
  connected: boolean;
  lifecycle: string;
  /** Last failure of a manual connection made from the Session view. */
  connectError: string | null;
  clearConnectError: () => void;
  refreshStatus: () => Promise<void>;
  refreshDevices: () => Promise<DeviceView[] | null>;
  /** Manual connection: `tcp_connect_and_configure` or `usb_connect_and_configure`. */
  connect: (params: ConnectParams) => Promise<CodecSelection>;
  /** `tcp_disconnect`: disconnects the active device. */
  disconnect: () => Promise<void>;
  startSession: () => Promise<void>;
  stopSession: () => Promise<void>;
};

const HostContext = createContext<HostContextValue | null>(null);

export function HostProvider({ children }: { children: React.ReactNode }) {
  const [backend, setBackend] = useState<BackendState>("loading");
  const [status, setStatus] = useState<AppStatus>(fallbackStatus);
  const [stats, setStats] = useState<SessionStats>(fallbackStats);
  const [inputStatus, setInputStatus] = useState<InputStatus | null>(null);
  const [platform, setPlatform] = useState("unknown");
  const [devices, setDevices] = useState<DeviceView[]>([]);
  const [connectError, setConnectError] = useState<string | null>(null);
  const alive = useRef(true);

  const refreshStatus = useCallback(async () => {
    try {
      const data = await invoke<AppStatus>("app_status");
      if (alive.current) {
        setStatus(data);
        setBackend("online");
      }
    } catch (_error) {
      if (alive.current) {
        setStatus(fallbackStatus);
        setBackend("offline");
      }
    }
  }, []);

  const refreshDevices = useCallback(async () => {
    try {
      const list = await invoke<DeviceView[]>("list_devices");
      if (alive.current) {
        setDevices(list ?? []);
      }
      return list ?? [];
    } catch (_error) {
      return null;
    }
  }, []);

  const refreshStats = useCallback(async () => {
    try {
      const data = await invoke<SessionStats>("session_stats_snapshot");
      if (alive.current) {
        setStats(data);
      }
    } catch (_error) {
      if (alive.current) {
        setStats(fallbackStats);
      }
    }
  }, []);

  const refreshInputStatus = useCallback(async () => {
    try {
      const data = await invoke<InputStatus>("input_status");
      if (alive.current) {
        setInputStatus(data);
      }
    } catch (_error) {
      if (alive.current) {
        setInputStatus(null);
      }
    }
  }, []);

  useEffect(() => {
    alive.current = true;
    let unlisten: (() => void) | null = null;

    invoke<string>("platform_name")
      .then((value) => alive.current && setPlatform(value))
      .catch(() => alive.current && setPlatform("unknown"));

    refreshStatus();
    refreshDevices();
    refreshStats();
    refreshInputStatus();

    // Registry and connection changes arrive as events. Counters (frames, packets) do not
    // raise one, so the list is also re-read on the fast timer.
    if (isTauri()) {
      (async () => {
        try {
          const { listen } = await import("@tauri-apps/api/event");
          const stop = await listen<DeviceView[]>("devices-changed", (event) => {
            if (alive.current && Array.isArray(event.payload)) {
              setDevices(event.payload);
            }
          });
          if (alive.current) {
            unlisten = stop;
          } else {
            stop();
          }
        } catch (_error) {
          // The timer below still keeps the list current.
        }
      })();
    }

    const fast = setInterval(() => {
      refreshStats();
      refreshInputStatus();
      refreshDevices();
    }, 2000);
    const slow = setInterval(refreshStatus, 5000);
    return () => {
      alive.current = false;
      clearInterval(fast);
      clearInterval(slow);
      unlisten?.();
    };
  }, [refreshStatus, refreshDevices, refreshStats, refreshInputStatus]);

  const connect = useCallback(
    async (params: ConnectParams) => {
      const overUsb = params.transport === "usb";
      const session = {
        width: params.width,
        height: params.height,
        hostWidth: params.hostWidth,
        hostHeight: params.hostHeight,
        encoderId: params.encoderId,
        clientCodecMask: codecMask(params.codecs),
      };
      try {
        const selection = overUsb
          ? await invoke<CodecSelection>("usb_connect_and_configure", {
              serial: params.usbSerial || null,
              ...session,
            })
          : await invoke<CodecSelection>("tcp_connect_and_configure", {
              host: params.host.trim(),
              port: params.port,
              ...session,
            });
        setConnectError(null);
        await Promise.all([refreshStatus(), refreshInputStatus(), refreshDevices()]);
        return selection;
      } catch (err) {
        const message =
          typeof err === "string" && err.trim()
            ? err
            : err instanceof Error && err.message
              ? err.message
              : overUsb
                ? "Unable to connect via USB."
                : "Unable to connect via TCP.";
        setConnectError(message);
        refreshStatus();
        refreshDevices();
        throw new Error(message);
      }
    },
    [refreshStatus, refreshInputStatus, refreshDevices]
  );

  const disconnect = useCallback(async () => {
    await invoke("tcp_disconnect");
    setConnectError(null);
    await Promise.all([refreshStatus(), refreshInputStatus(), refreshDevices()]);
  }, [refreshStatus, refreshInputStatus, refreshDevices]);

  const startSession = useCallback(async () => {
    try {
      await invoke("start_session");
    } finally {
      refreshStatus();
      refreshDevices();
    }
  }, [refreshStatus, refreshDevices]);

  const stopSession = useCallback(async () => {
    try {
      await invoke("stop_session");
    } finally {
      refreshStatus();
      refreshDevices();
    }
  }, [refreshStatus, refreshDevices]);

  const lifecycle = status.session?.lifecycle ?? "idle";
  const connectedDevices = useMemo(() => devices.filter((device) => device.state === "connected"), [devices]);
  const activeDevice = useMemo(() => devices.find((device) => device.isActive) ?? null, [devices]);
  const connected = inputStatus ? inputStatus.connected : activeDevice?.state === "connected";

  const value = useMemo<HostContextValue>(
    () => ({
      backend,
      status,
      stats,
      inputStatus,
      platform,
      devices,
      setDevices,
      connectedDevices,
      activeDevice,
      connected,
      lifecycle,
      connectError,
      clearConnectError: () => setConnectError(null),
      refreshStatus,
      refreshDevices,
      connect,
      disconnect,
      startSession,
      stopSession,
    }),
    [
      backend,
      status,
      stats,
      inputStatus,
      platform,
      devices,
      connectedDevices,
      activeDevice,
      connected,
      lifecycle,
      connectError,
      refreshStatus,
      refreshDevices,
      connect,
      disconnect,
      startSession,
      stopSession,
    ]
  );

  return <HostContext.Provider value={value}>{children}</HostContext.Provider>;
}

export function useHost(): HostContextValue {
  const value = useContext(HostContext);
  if (!value) {
    throw new Error("useHost must be used inside HostProvider");
  }
  return value;
}

/** "streaming" -> "Streaming" */
export const titleCase = (value: string) => (value ? value.charAt(0).toUpperCase() + value.slice(1) : value);

const CODEC_NAMES: Record<number, string> = {
  1: "H.264",
  2: "H.265 HEVC",
  3: "AV1",
  4: "VP9",
  5: "H.266",
  6: "EVC",
  7: "LCEVC",
};

/**
 * Codec and encoder backend of the current session (`session_state_snapshot`), re-read when
 * the session changes state. The backend keeps the last values after a disconnect, so only
 * show them while a device is connected.
 */
export function useSessionSnapshot(): { codecName: string | null; encoderBackend: string | null } {
  const { lifecycle, connected } = useHost();
  const [snapshot, setSnapshot] = useState<{ codecName: string | null; encoderBackend: string | null }>({
    codecName: null,
    encoderBackend: null,
  });

  useEffect(() => {
    let cancelled = false;
    invoke<[number | null, string | null]>("session_state_snapshot")
      .then(([codecId, encoderBackend]) => {
        if (!cancelled) {
          setSnapshot({
            codecName: codecId == null ? null : CODEC_NAMES[codecId] ?? `Codec ${codecId}`,
            encoderBackend: encoderBackend ?? null,
          });
        }
      })
      .catch(() => {
        if (!cancelled) {
          setSnapshot({ codecName: null, encoderBackend: null });
        }
      });
    return () => {
      cancelled = true;
    };
  }, [lifecycle, connected]);

  return snapshot;
}

/** "windows" -> "Windows", "macos" -> "macOS": the host's `platform_name` for display. */
export const platformLabel = (platform: string) =>
  ({ windows: "Windows", macos: "macOS", linux: "Linux" } as Record<string, string>)[platform] ?? titleCase(platform);
