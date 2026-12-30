import { afterEach, describe, expect, it, vi } from "vitest";

import {
  DEMO_ANALYTICS_PATH,
  loadDemoAnalytics,
  resetDemoAnalytics,
} from "./demoAnalytics";

const SCRIPT = "https://counter.example.com/script.js";
const WEBSITE_ID = "0b6f6f4e-1c2d-4e5f-8a9b-0c1d2e3f4a5b";

function answer(body: unknown, status = 200): Response {
  return new Response(JSON.stringify(body), {
    status,
    headers: { "content-type": "application/json" },
  });
}

function counterTags(): HTMLScriptElement[] {
  return Array.from(document.querySelectorAll("script")).filter((script) =>
    script.src.startsWith("https://counter.example.com/"),
  );
}

afterEach(() => {
  resetDemoAnalytics();
  document.head.innerHTML = "";
  vi.restoreAllMocks();
});

describe("loadDemoAnalytics (ADR-55)", () => {
  it("adds the demo's Umami script once, deferred and naming the website", async () => {
    const fetchSpy = vi
      .spyOn(globalThis, "fetch")
      .mockResolvedValue(
        answer({ umami: { script: SCRIPT, website_id: WEBSITE_ID } }),
      );

    await loadDemoAnalytics();

    const [request, init] = fetchSpy.mock.calls[0];
    expect(String(request)).toBe(DEMO_ANALYTICS_PATH);
    expect(init?.cache).toBe("no-store");
    const tags = counterTags();
    expect(tags).toHaveLength(1);
    expect(tags[0].src).toBe(SCRIPT);
    expect(tags[0].defer).toBe(true);
    expect(tags[0].dataset.websiteId).toBe(WEBSITE_ID);
  });

  it("adds nothing when the demo counts nothing", async () => {
    vi.spyOn(globalThis, "fetch").mockResolvedValue(answer({ umami: null }));

    await loadDemoAnalytics();

    expect(document.querySelectorAll("script")).toHaveLength(0);
  });

  it("asks once per page load, so a second call adds no second tag", async () => {
    const fetchSpy = vi
      .spyOn(globalThis, "fetch")
      .mockResolvedValue(
        answer({ umami: { script: SCRIPT, website_id: WEBSITE_ID } }),
      );

    await Promise.all([loadDemoAnalytics(), loadDemoAnalytics()]);
    await loadDemoAnalytics();

    expect(fetchSpy).toHaveBeenCalledTimes(1);
    expect(counterTags()).toHaveLength(1);
  });

  it("adds nothing and throws nothing when the answer is a refusal or not the expected shape", async () => {
    for (const response of [
      answer({ error: "not found" }, 404),
      answer({ umami: { script: SCRIPT } }),
      answer({ umami: { script: 7, website_id: WEBSITE_ID } }),
      new Response("not json", { status: 200 }),
    ]) {
      resetDemoAnalytics();
      vi.spyOn(globalThis, "fetch").mockResolvedValue(response);
      await expect(loadDemoAnalytics()).resolves.toBeUndefined();
      expect(document.querySelectorAll("script")).toHaveLength(0);
    }
  });

  it("adds nothing and throws nothing when the request fails", async () => {
    vi.spyOn(globalThis, "fetch").mockRejectedValue(new TypeError("offline"));

    await expect(loadDemoAnalytics()).resolves.toBeUndefined();
    expect(document.querySelectorAll("script")).toHaveLength(0);
  });
});
