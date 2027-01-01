"use client";

import { useEffect, useState } from "react";
import type { Target } from "./release";

type Hints = { getHighEntropyValues?: (names: string[]) => Promise<{ architecture?: string }> };

/** The system somebody picked, beginning with the one they are on. */
export function useTarget() {
  const [target, setTarget] = useState<Target>("windows-x64");
  useEffect(() => {
    let live = true;
    const agent = navigator.userAgent;
    const os = /linux|cros/i.test(agent) && !/android/i.test(agent) ? "linux" : "windows";
    const pick = (arch: "x64" | "arm64") => live && setTarget(`${os}-${arch}`);
    const hints = (navigator as Navigator & { userAgentData?: Hints }).userAgentData;
    (hints?.getHighEntropyValues?.(["architecture"]) ?? Promise.reject()).then(
      (h) => pick(h.architecture === "arm" ? "arm64" : "x64"),
      () => pick(/aarch64|arm64/i.test(agent) ? "arm64" : "x64"),
    );
    return () => {
      live = false;
    };
  }, []);
  return [target, setTarget] as const;
}
