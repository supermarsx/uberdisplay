// Guarded access to the Tauri 1 runtime. Every call goes through here so the UI
// also loads in a plain browser (no backend): calls reject and views show their
// offline state instead of throwing.

export const isTauri = (): boolean =>
  typeof window !== "undefined" && "__TAURI_IPC__" in window;

export async function invoke<T = void>(command: string, args?: Record<string, unknown>): Promise<T> {
  if (!isTauri()) {
    throw new Error("The host backend is not available in this window.");
  }
  const api = await import("@tauri-apps/api/tauri");
  return api.invoke<T>(command, args);
}

/** Message of a rejected command: Tauri commands reject with a plain string. */
export function describeError(err: unknown, fallback: string): string {
  if (typeof err === "string" && err.trim()) {
    return err;
  }
  if (err instanceof Error && err.message) {
    return err.message;
  }
  return fallback;
}
