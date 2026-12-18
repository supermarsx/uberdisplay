"use client";

// The Preferences page was split up in the host redesign. Its parts now live at:
//   Stream defaults, display target, virtual displays, Linux Xvfb  -> app/display/page.tsx
//   Driver manager, service, driver pipe toggles, GPU (Windows)    -> app/driver/page.tsx
//   Remote input switches and injection status                     -> app/input/page.tsx
//   Theme, profiles, defaults                                      -> app/settings/page.tsx
// Add new preference controls to the matching view, not here.

import { useRouter } from "next/navigation";
import { useEffect } from "react";
import { Loading } from "../components/ui";

export default function PreferencesRedirect() {
  const router = useRouter();
  useEffect(() => {
    router.replace("/settings");
  }, [router]);
  return <Loading>Opening Settings</Loading>;
}
