"use client";

// F1 and Ctrl+K open Help from any view. Mounted once in the window shell.

import { usePathname, useRouter } from "next/navigation";
import { useEffect } from "react";

/** Set before navigating to Help so the view puts the cursor in its search box. */
export const FOCUS_FLAG = "ud-help-focus-search";
/** Sent when Help is already open. */
export const FOCUS_EVENT = "ud-help-focus-search";

export function HelpIcon({ size = 18 }: { size?: number }) {
  return (
    <svg
      width={size}
      height={size}
      viewBox="0 0 20 20"
      fill="none"
      stroke="currentColor"
      strokeWidth={1.5}
      strokeLinecap="round"
      strokeLinejoin="round"
      aria-hidden
      focusable={false}
    >
      <path d="M10 5.5C8.2 4.3 5.6 4 3 4.2v10.6c2.6-.2 5.2.1 7 1.3 1.8-1.2 4.4-1.5 7-1.3V4.2c-2.6-.2-5.2.1-7 1.3z" />
      <path d="M10 5.5v10.6" />
    </svg>
  );
}

export default function HelpShortcuts() {
  const router = useRouter();
  const pathname = usePathname() ?? "/";

  useEffect(() => {
    const onHelp = pathname.replace(/\/+$/, "").replace(/\.html$/, "") === "/help";
    const onKey = (event: KeyboardEvent) => {
      const f1 = event.key === "F1" && !event.ctrlKey && !event.metaKey && !event.altKey;
      const find = (event.ctrlKey || event.metaKey) && !event.altKey && !event.shiftKey && event.key.toLowerCase() === "k";
      if (!f1 && !find) return;
      // A dialog that is open keeps the keyboard.
      if (document.querySelector("dialog[open]")) return;
      event.preventDefault();
      if (onHelp) {
        if (find) window.dispatchEvent(new Event(FOCUS_EVENT));
        return;
      }
      if (find) {
        try {
          window.sessionStorage.setItem(FOCUS_FLAG, "1");
        } catch {
          // Without storage Help still opens; the cursor just is not placed.
        }
      }
      router.push("/help");
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [pathname, router]);

  return null;
}
