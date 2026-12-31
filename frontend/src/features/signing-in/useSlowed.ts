import { useEffect, useState } from "react";

import type { Refusal } from "./signInApi";

/** A form that has to wait after too many wrong tries (#1045). The server keeps
 * count, and the page only shows how long it takes. */
export type Slowed = {
  /** Seconds until the form can be sent again, 0 when it can be. */
  wait: number;
  message: string | null;
  /** Whether `refusal` slows the form down, and the wait has now begun. */
  by: (refusal: Refusal) => boolean;
};

export function useSlowed(): Slowed {
  const [refused, setRefused] = useState<{
    until: number;
    message: string;
  } | null>(null);
  const [wait, setWait] = useState(0);
  useEffect(() => {
    if (!refused) {
      return;
    }
    // By the clock, since a tab in the background gets few ticks.
    const timer = window.setInterval(() => {
      const left = Math.ceil((refused.until - Date.now()) / 1000);
      setWait((before) => Math.max(0, Math.min(before, left)));
      if (left <= 0) {
        setRefused(null);
      }
    }, 250);
    return () => window.clearInterval(timer);
  }, [refused]);
  return {
    wait,
    message: wait > 0 ? (refused?.message ?? null) : null,
    by: ({ code, message, retryAfter = 1 }) => {
      if (code !== "too_many_tries") {
        return false;
      }
      setRefused({ until: Date.now() + retryAfter * 1000, message });
      setWait(retryAfter);
      return true;
    },
  };
}

/** What the button of a form says, which counts down while it waits. */
export const sendLabel = <T>(wait: number, label: T): T | string =>
  wait > 0 ? `Try again in ${wait} s` : label;
