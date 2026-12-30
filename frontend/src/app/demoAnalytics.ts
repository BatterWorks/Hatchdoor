// What a demo counts its visits with (ADR-55). The app adds the Umami script
// itself, rather than the server writing it into the page, because a
// returning visitor's service worker answers with the page it keeps, which
// carries none of the server's additions. Only a demo asks: the server has no
// such address outside demo mode.

import { apiFetch } from "../api/api";

export const DEMO_ANALYTICS_PATH = "/api/v1/demo/analytics";

type DemoAnalyticsResponse = {
  umami: { script: string; website_id: string } | null;
};

let loading: Promise<void> | null = null;

/** Ask the demo once per page load and add its Umami script, if it names
 * one. Umami counts the app's own navigation from there, so a second call
 * adds nothing. Never throws: a demo that cannot say counts nothing. */
export function loadDemoAnalytics(): Promise<void> {
  loading ??= addCounter().catch(() => undefined);
  return loading;
}

/** Forget the page load's answer. Tests only. */
export function resetDemoAnalytics(): void {
  loading = null;
}

async function addCounter(): Promise<void> {
  const response = await apiFetch(DEMO_ANALYTICS_PATH, { cache: "no-store" });
  if (!response.ok) {
    return;
  }
  const body = (await response.json()) as Partial<DemoAnalyticsResponse>;
  const umami = body.umami;
  if (
    !umami ||
    typeof umami.script !== "string" ||
    typeof umami.website_id !== "string"
  ) {
    return;
  }
  const script = document.createElement("script");
  script.defer = true;
  script.src = umami.script;
  script.dataset.websiteId = umami.website_id;
  document.head.appendChild(script);
}
