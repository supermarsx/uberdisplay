// Guarded access to the Tauri 1 runtime. Every call goes through here so the UI
// also loads in a plain browser (no backend): calls reject and views show their
// offline state instead of throwing.
//
// Every rejection leaves here as an `IpcError`: a stable `code`, a `message` that says what
// failed, an optional `hint` that says what to do, and the `command` it came from. Commands
// that still reject with plain text are sorted into a code by what the text says, with the
// same codes the host uses (pc/src-tauri/src/errors.rs). A call that does not answer in
// time rejects with `ipc.timeout`, and failures are written to the diagnostics event log.

export const isTauri = (): boolean =>
  typeof window !== "undefined" && "__TAURI_IPC__" in window;

export type IpcErrorCode =
  | "ipc.unavailable"
  | "ipc.timeout"
  | "unknown"
  | (string & {});

export class IpcError extends Error {
  code: IpcErrorCode;
  hint?: string;
  detail?: string;
  command?: string;

  constructor(code: IpcErrorCode, message: string, options: { hint?: string; detail?: string; command?: string } = {}) {
    super(message);
    this.name = "IpcError";
    this.code = code;
    this.hint = options.hint;
    this.detail = options.detail;
    this.command = options.command;
  }
}

/** Text fragments (lower case, all must be present), the code and what to do about it. */
const RULES: [string[], string, string?][] = [
  [["unknown device"], "device.unknown", "The device may have been removed. Go back to Devices and choose one from the list."],
  [["unauthorized"], "adb.unauthorized", "Unlock the device and accept the USB debugging prompt, then try again."],
  [["adb", "not found"], "adb.missing", "Install Android platform tools, or use Wi-Fi or another USB mode for this device."],
  [["adb", "forward"], "adb.forward", "Unplug the device and plug it in again."],
  [["adb", "server"], "adb.server", "Another program may hold the adb server. Close it, then try again."],
  [["address already in use"], "net.portInUse", "Another program uses this port. Close it or choose another port."],
  [["only one usage of each socket address"], "net.portInUse", "Another program uses this port. Close it or choose another port."],
  [["connection refused"], "net.refused", "Open the app on the device and check the address and port."],
  [["actively refused"], "net.refused", "Open the app on the device and check the address and port."],
  [["timed out"], "net.timeout", "Check that the device is on, reachable and has the app open, then try again."],
  [["not connected"], "device.notConnected", "Connect the device first."],
  [["is not attached to the desktop"], "capture.displayMissing", "Choose another display for this device, or attach the display again."],
  [["access is denied"], "capture.accessDenied", "Windows refused. A secure screen or protected content may be showing."],
  [["access lost"], "capture.lost", "The display changed while it was captured. Start the stream again."],
  [["encoder"], "encoder.failed", "Choose another encoder or codec for this device, or lower the stream size."],
  [["unsupported codec"], "codec.unsupported", "Choose a codec both this PC and the device support."],
  [["no negotiated codec"], "session.notReady", "Connect the device and wait for the handshake to finish, then start the stream."],
  [["no session config"], "session.notReady", "Connect the device and wait for the handshake to finish, then start the stream."],
  [["driver", "not installed"], "driver.missing", "Install the virtual display driver from the Driver view."],
  [["cannot save"], "store.write", "Check that the app data folder can be written to and the disk is not full. The previous value is kept."],
  [["invalid"], "value.invalid", "Check the value and try again."],
];

/** Sorts a failure reported as text into a code and a hint. Exported for its test. */
export function classifyMessage(text: string): { code: string; hint?: string } {
  const lower = text.toLowerCase();
  const rule = RULES.find(([fragments]) => fragments.every((fragment) => lower.includes(fragment)));
  return rule ? { code: rule[1], hint: rule[2] } : { code: "unknown" };
}

/** Any rejection as an `IpcError`. */
export function toIpcError(err: unknown, command?: string): IpcError {
  if (err instanceof IpcError) {
    return err;
  }
  // A structured error from the host: { code, message, hint?, detail? }.
  if (err && typeof err === "object" && "code" in err && "message" in err) {
    const structured = err as { code: unknown; message: unknown; hint?: unknown; detail?: unknown };
    return new IpcError(String(structured.code), String(structured.message), {
      hint: typeof structured.hint === "string" ? structured.hint : undefined,
      detail: typeof structured.detail === "string" ? structured.detail : undefined,
      command,
    });
  }
  const text = typeof err === "string" ? err.trim() : err instanceof Error ? err.message : "";
  if (!text) {
    return new IpcError("unknown", "The host reported a failure without saying why.", { command });
  }
  const { code, hint } = classifyMessage(text);
  return new IpcError(code, text, { hint, command });
}

/** How long a command may take before the interface stops waiting for it. */
export const DEFAULT_TIMEOUT_MS = 15_000;

/** Commands that do real work before they answer: installs, connects, stream starts, exports. */
const SLOW_COMMANDS: Record<string, number> = {
  connect_device: 45_000,
  connect_all_devices: 60_000,
  stream_to_device: 45_000,
  start_session: 45_000,
  configure_device_session: 30_000,
  install_driver: 180_000,
  uninstall_driver: 180_000,
  export_diagnostics: 60_000,
  export_logs: 60_000,
  launch_device_app: 30_000,
  add_usb_device: 45_000,
};

/** Commands whose failures are not worth a log line each: they run on a timer. */
const QUIET_COMMANDS = new Set([
  "record_event",
  "app_status",
  "list_devices",
  "available_devices",
  "session_stats_snapshot",
  "input_status",
  "device_pointer_mapping",
  "display_thumbnail",
  "list_events",
]);

const lastLogged = new Map<string, number>();

/** Writes a failure to the diagnostics event log: at most one line per command and code every ten seconds. */
function logFailure(error: IpcError) {
  const command = error.command ?? "unknown";
  if (QUIET_COMMANDS.has(command) || error.code === "ipc.unavailable") {
    return;
  }
  const key = `${command}:${error.code}`;
  const now = Date.now();
  if (now - (lastLogged.get(key) ?? 0) < 10_000) {
    return;
  }
  lastLogged.set(key, now);
  void reportEvent("warning", `command.failed.${error.code}`, `${command} failed: ${error.message}`);
}

/**
 * Writes a line to the diagnostics event log (the host prefixes the code with `ui.`).
 * Never throws: logging a failure must not cause another one.
 */
export async function reportEvent(severity: "info" | "warning" | "error", code: string, message: string, deviceId?: string): Promise<void> {
  if (!isTauri()) {
    return;
  }
  try {
    const api = await import("@tauri-apps/api/tauri");
    await api.invoke("record_event", { severity, code, message: message.slice(0, 600), deviceId: deviceId ?? null });
  } catch (_error) {
    // The host is not answering; there is nowhere to write this.
  }
}

export type InvokeOptions = {
  /** Milliseconds to wait for the answer. Defaults by command, 15 s for most. */
  timeoutMs?: number;
};

export async function invoke<T = void>(command: string, args?: Record<string, unknown>, options: InvokeOptions = {}): Promise<T> {
  if (!isTauri()) {
    throw new IpcError("ipc.unavailable", "The host backend is not available in this window.", { command });
  }
  const api = await import("@tauri-apps/api/tauri");
  const timeoutMs = options.timeoutMs ?? SLOW_COMMANDS[command] ?? DEFAULT_TIMEOUT_MS;
  let timer: ReturnType<typeof setTimeout> | undefined;
  const timeout = new Promise<never>((_, reject) => {
    timer = setTimeout(
      () =>
        reject(
          new IpcError("ipc.timeout", `The host took too long to answer (more than ${Math.round(timeoutMs / 1000)} s).`, {
            hint: "It may still finish. Check the result before trying again.",
            command,
          })
        ),
      timeoutMs
    );
  });
  try {
    return await Promise.race([api.invoke<T>(command, args), timeout]);
  } catch (err) {
    const error = toIpcError(err, command);
    logFailure(error);
    throw error;
  } finally {
    clearTimeout(timer);
  }
}

/** A call that never throws: the value, or the error. */
export type IpcResult<T> = { ok: true; value: T } | { ok: false; error: IpcError };

export async function tryInvoke<T = void>(command: string, args?: Record<string, unknown>, options?: InvokeOptions): Promise<IpcResult<T>> {
  try {
    return { ok: true, value: await invoke<T>(command, args, options) };
  } catch (err) {
    return { ok: false, error: toIpcError(err, command) };
  }
}

/** What failed, why, and what to do: "Unable to save. Cannot save devices.json: disk full. Check that ...". */
export function describeError(err: unknown, fallback: string): string {
  if (err instanceof IpcError) {
    return err.hint ? `${err.message} ${err.hint}` : err.message;
  }
  if (typeof err === "string" && err.trim()) {
    return err;
  }
  if (err && typeof err === "object" && "message" in err && typeof (err as { message: unknown }).message === "string") {
    const message = (err as { message: string }).message;
    if (message) {
      return message;
    }
  }
  return fallback;
}

/** "<what failed>: <reason>" for a toast or an inline error. */
export function failureText(what: string, err: unknown): string {
  const reason = describeError(err, "");
  return reason ? `${what.replace(/\.$/, "")}: ${reason}` : what;
}
