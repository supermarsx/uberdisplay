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

/** Where a failure came from on the host (`ErrorTrace` in pc/src-tauri/src/errors.rs). */
export type HostTrace = {
  /** The failure and each cause behind it, outermost first. */
  chain: string[];
  /** The host's own call stack frames. */
  frames: string[];
  thread: string;
};

export class IpcError extends Error {
  code: IpcErrorCode;
  hint?: string;
  detail?: string;
  command?: string;
  /** The arguments of the command, with secrets and private values taken out. */
  args?: string;
  /** When it failed (ISO time). */
  at: string;
  /** The device the command was about, when it named one. */
  deviceId?: string;
  /** The interface's call stack at the place that made the call. */
  callStack?: string;
  /** The host's cause chain and call stack. */
  trace?: HostTrace;

  constructor(
    code: IpcErrorCode,
    message: string,
    options: { hint?: string; detail?: string; command?: string; trace?: HostTrace } = {}
  ) {
    super(message);
    this.name = "IpcError";
    this.code = code;
    this.hint = options.hint;
    this.detail = options.detail;
    this.command = options.command;
    this.trace = options.trace;
    this.at = new Date().toISOString();
  }
}

/** Argument names whose values are never shown or copied. */
const SECRET_NAME = /pass|secret|token|key|pin|code|credential|auth/i;
/** Argument names whose values identify a person, a device or a place on the network. */
const PRIVATE_NAME = /serial|address|host|ip$|^ip|name|label|path|folder|ssid/i;

/**
 * Takes private-looking shapes out of text, the way the diagnostics report does
 * (`redact_shapes` in pc/src-tauri/src/redact.rs): IPv4 addresses other than loopback,
 * 32-digit hexadecimal ids, and the name in a user folder path.
 */
export function redactShapes(text: string): string {
  return text
    .replace(/([A-Za-z]:[\\/]+Users[\\/]+)[^\\/\s"']+/gi, "$1<user>")
    .replace(/(\/(?:home|Users)\/)[^\/\s"']+/g, "$1<user>")
    .replace(/(?<![\w.])(\d{1,3})\.(\d{1,3})\.(\d{1,3})\.(\d{1,3})(?![\w.]*\d)/g, (found) =>
      found.startsWith("127.") || found === "0.0.0.0" ? found : "<address>"
    )
    .replace(/(?<![0-9a-fA-F])[0-9a-fA-F]{32}(?![0-9a-zA-Z])/g, "<id>");
}

/** A command's arguments as text for a report: secrets and private values replaced. */
export function redactArgs(args: Record<string, unknown> | undefined): string {
  if (!args || Object.keys(args).length === 0) {
    return "none";
  }
  const clean = (name: string, value: unknown, depth: number): unknown => {
    if (value === null || value === undefined || typeof value === "boolean" || typeof value === "number") {
      return value;
    }
    if (SECRET_NAME.test(name)) {
      return "<redacted>";
    }
    if (typeof value === "string") {
      if (PRIVATE_NAME.test(name) || /id$/i.test(name)) {
        return value === "" ? "" : `<${name}>`;
      }
      return redactShapes(value.length > 200 ? `${value.slice(0, 200)}...` : value);
    }
    if (Array.isArray(value)) {
      return depth > 3 ? "[...]" : value.slice(0, 20).map((item) => clean(name, item, depth + 1));
    }
    if (typeof value === "object") {
      if (depth > 3) {
        return "{...}";
      }
      return Object.fromEntries(Object.entries(value as Record<string, unknown>).map(([key, inner]) => [key, clean(key, inner, depth + 1)]));
    }
    return String(value);
  };
  try {
    return JSON.stringify(Object.fromEntries(Object.entries(args).map(([key, value]) => [key, clean(key, value, 0)])));
  } catch (_error) {
    return "not shown";
  }
}

/** The interface's own frames of a call stack, without the wrapper's. */
function callerFrames(stack: string | undefined): string | undefined {
  if (!stack) {
    return undefined;
  }
  const lines = stack
    .split("\n")
    .map((line) => line.trim())
    .filter((line) => line.startsWith("at ") || line.includes("@"))
    .filter((line) => !/lib[\\/]tauri\.ts|node_modules|webpack-internal:\/\/\/\(app-pages-browser\)\/\.\/node_modules/.test(line));
  return lines.length > 0 ? lines.slice(0, 16).join("\n") : undefined;
}

/**
 * Everything known about a failure as text, for "Copy details" and the event log: what was
 * attempted, code, message, hint, the command and its arguments (redacted), time, device,
 * the host's causes and stack, and the interface's stack. Private-looking shapes are taken
 * out of the whole text.
 */
export function failureDetails(err: unknown, what?: string, componentStack?: string | null): string {
  const error = toIpcError(err);
  const lines: string[] = [];
  if (what) {
    lines.push(`Attempted: ${what}`);
  }
  lines.push(`Code: ${error.code}`);
  lines.push(`Message: ${error.message}`);
  if (error.hint) lines.push(`What to do: ${error.hint}`);
  if (error.detail) lines.push(`Detail: ${error.detail}`);
  if (error.command) lines.push(`Command: ${error.command}`);
  if (error.args) lines.push(`Arguments: ${error.args}`);
  lines.push(`Time: ${error.at}`);
  if (error.deviceId) lines.push("Device: <deviceId>");
  if (error.trace) {
    error.trace.chain.slice(1).forEach((cause, index) => lines.push(`Caused by (${index + 1}): ${cause}`));
    lines.push(`Host thread: ${error.trace.thread}`);
    if (error.trace.frames.length > 0) {
      lines.push("Host stack:");
      error.trace.frames.forEach((frame) => lines.push(`  at ${frame}`));
    }
  }
  // A plain error (a view that threw) keeps the stack of its throw, not of this conversion.
  const thrown = err instanceof Error && !(err instanceof IpcError) ? err.stack : undefined;
  const stack = error.callStack ?? callerFrames(thrown ?? error.stack);
  if (stack) {
    lines.push("Interface stack:");
    stack.split("\n").forEach((frame) => lines.push(`  ${frame}`));
  }
  if (componentStack) {
    lines.push("Component stack:");
    componentStack
      .split("\n")
      .map((line) => line.trim())
      .filter(Boolean)
      .slice(0, 20)
      .forEach((frame) => lines.push(`  ${frame}`));
  }
  return redactShapes(lines.join("\n"));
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
    const structured = err as { code: unknown; message: unknown; hint?: unknown; detail?: unknown; trace?: unknown };
    const trace = structured.trace as Partial<HostTrace> | null | undefined;
    return new IpcError(String(structured.code), String(structured.message), {
      hint: typeof structured.hint === "string" ? structured.hint : undefined,
      detail: typeof structured.detail === "string" ? structured.detail : undefined,
      command,
      trace:
        trace && typeof trace === "object"
          ? {
              chain: Array.isArray(trace.chain) ? trace.chain.map(String) : [],
              frames: Array.isArray(trace.frames) ? trace.frames.map(String) : [],
              thread: typeof trace.thread === "string" ? trace.thread : "",
            }
          : undefined,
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
  // These wait for the Windows permission prompt, which the owner may take a while to answer.
  install_vdd_service: 180_000,
  start_vdd_service: 180_000,
  stop_vdd_service: 180_000,
  virtual_driver_action: 180_000,
  restart_as_administrator: 180_000,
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
  "driver_readiness",
  "elevation_status",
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
  // The whole failure, redacted, so the saved report has the causes and both stacks.
  void reportEvent("warning", `command.failed.${error.code}`, `${command} failed: ${error.message}\n${failureDetails(error)}`, undefined, 6000);
}

/**
 * Writes a line to the diagnostics event log (the host prefixes the code with `ui.`).
 * Never throws: logging a failure must not cause another one.
 */
export async function reportEvent(
  severity: "info" | "warning" | "error",
  code: string,
  message: string,
  deviceId?: string,
  limit = 600
): Promise<void> {
  if (!isTauri()) {
    return;
  }
  try {
    const api = await import("@tauri-apps/api/tauri");
    await api.invoke("record_event", { severity, code, message: message.slice(0, limit), deviceId: deviceId ?? null });
  } catch (_error) {
    // The host is not answering; there is nowhere to write this.
  }
}

export type InvokeOptions = {
  /** Milliseconds to wait for the answer. Defaults by command, 15 s for most. */
  timeoutMs?: number;
};

export async function invoke<T = void>(command: string, args?: Record<string, unknown>, options: InvokeOptions = {}): Promise<T> {
  // Made here, before anything is awaited, so the stack points at the caller.
  const origin = new Error(command);
  const describe = (error: IpcError): IpcError => {
    error.args = redactArgs(args);
    error.callStack = callerFrames(origin.stack);
    const device = args?.deviceId;
    if (typeof device === "string" && device) {
      error.deviceId = device;
    }
    return error;
  };
  if (!isTauri()) {
    throw describe(new IpcError("ipc.unavailable", "The host backend is not available in this window.", { command }));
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
    const error = describe(toIpcError(err, command));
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
