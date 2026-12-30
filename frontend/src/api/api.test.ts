import { afterEach, describe, expect, it, vi } from "vitest";

import {
  forgetSignedInPerson,
  noteSignedInPerson,
  resetAppPerson,
  takeAppPerson,
} from "../lib/appPerson";
import {
  apiFetch,
  DEFAULT_FETCH_TIMEOUT_MS,
  noteSignedIn,
  onUnauthorized,
} from "./api";
import {
  resetProxySignIn,
  signInAlreadyTried,
  takeSignInMarker,
} from "./proxySignIn";

afterEach(() => {
  window.localStorage.clear();
  vi.restoreAllMocks();
  vi.useRealTimers();
});

describe("apiFetch", () => {
  it("passes an abort signal to fetch so stalled requests can time out", async () => {
    const fetchSpy = vi
      .spyOn(globalThis, "fetch")
      .mockResolvedValue(new Response("ok"));

    await apiFetch("/api/tree");

    const [, init] = fetchSpy.mock.calls[0] ?? [];
    expect(init?.signal).toBeInstanceOf(AbortSignal);
  });

  it("says when nobody is at the page", async () => {
    vi.useFakeTimers();
    const fetchSpy = vi
      .spyOn(globalThis, "fetch")
      .mockImplementation(async () => new Response("ok"));
    const said = async () => {
      await apiFetch("/api/v1/vaults", { headers: { Accept: "text/plain" } });
      const headers = new Headers(fetchSpy.mock.calls.at(-1)?.[1]?.headers);
      expect(headers.get("Accept")).toBe("text/plain");
      return headers.get("X-Hatchdoor-Unattended");
    };
    window.dispatchEvent(new Event("pointerdown"));
    expect(await said()).toBeNull();
    vi.advanceTimersByTime(11 * 60_000);
    expect(await said()).toBe("1");
  });

  it("says whose page it is, once it knows (#1062)", async () => {
    const fetchSpy = vi
      .spyOn(globalThis, "fetch")
      .mockImplementation(async () => new Response("ok"));
    const said = async () => {
      await apiFetch("/api/v1/vaults");
      const headers = new Headers(fetchSpy.mock.calls.at(-1)?.[1]?.headers);
      return headers.get("X-Hatchdoor-Person");
    };
    try {
      expect(await said()).toBeNull();
      noteSignedInPerson("id-lotte");
      takeAppPerson();
      // Somebody else in another tab does not change whose page this is.
      noteSignedInPerson("id-bram");
      expect(await said()).toBe("id-lotte");
    } finally {
      forgetSignedInPerson();
      resetAppPerson();
    }
  });

  it("aborts requests that never settle", async () => {
    vi.useFakeTimers();
    vi.spyOn(globalThis, "fetch").mockImplementation(
      (_input, init) =>
        new Promise<Response>((_resolve, reject) => {
          init?.signal?.addEventListener("abort", () => {
            reject(
              init.signal?.reason ?? new DOMException("Aborted", "AbortError"),
            );
          });
        }),
    );

    const request = apiFetch("/api/tree");
    const rejection = expect(request).rejects.toMatchObject({
      name: "AbortError",
    });
    await vi.advanceTimersByTimeAsync(DEFAULT_FETCH_TIMEOUT_MS);

    await rejection;
  });

  it("honors a per-call timeoutMs override instead of the default timeout", async () => {
    vi.useFakeTimers();
    let aborted = false;
    vi.spyOn(globalThis, "fetch").mockImplementation(
      (_input, init) =>
        new Promise<Response>((_resolve, reject) => {
          init?.signal?.addEventListener("abort", () => {
            aborted = true;
            reject(
              init.signal?.reason ?? new DOMException("Aborted", "AbortError"),
            );
          });
        }),
    );

    const request = apiFetch("/api/attachment", {
      method: "POST",
      timeoutMs: 60_000,
    });
    const rejection = expect(request).rejects.toMatchObject({
      name: "AbortError",
    });

    await vi.advanceTimersByTimeAsync(DEFAULT_FETCH_TIMEOUT_MS);
    expect(aborted).toBe(false);

    await vi.advanceTimersByTimeAsync(60_000 - DEFAULT_FETCH_TIMEOUT_MS);
    expect(aborted).toBe(true);
    await rejection;
  });

  it("sends the caller's headers and adds no credential to them (#1034)", async () => {
    window.localStorage.setItem("hatchdoor_web_token", "left-from-2.x");
    const fetchSpy = vi
      .spyOn(globalThis, "fetch")
      .mockResolvedValue(new Response("ok"));

    await apiFetch("/api/tree", {
      headers: new Headers({ "X-Trace-Id": "trace-1" }),
    });

    const [url, init] = fetchSpy.mock.calls[0] ?? [];
    expect(url).toBe("/api/tree");
    expect([...new Headers(init?.headers)]).toEqual([
      ["x-trace-id", "trace-1"],
    ]);
  });
});

describe("unauthorized notifications", () => {
  afterEach(() => onUnauthorized(null));

  it("ignores a 401 answering a request sent before the page signed in", async () => {
    const handler = vi.fn();
    onUnauthorized(handler);
    let answer: (response: Response) => void = () => {};
    vi.spyOn(globalThis, "fetch").mockReturnValue(
      new Promise((resolve) => {
        answer = resolve;
      }),
    );

    const request = apiFetch("/api/v1/vaults");
    noteSignedIn();
    answer(new Response("", { status: 401 }));
    await request;

    expect(handler).not.toHaveBeenCalled();
  });

  it("reports Hatchdoor's own marked 401 as a Hatchdoor refusal", async () => {
    const handler = vi.fn();
    onUnauthorized(handler);
    vi.spyOn(globalThis, "fetch").mockResolvedValue(
      new Response("", {
        status: 401,
        headers: { "X-Hatchdoor-Auth": "required" },
      }),
    );

    await apiFetch("/api/v1/vaults");

    expect(handler).toHaveBeenCalledExactlyOnceWith("hatchdoor");
  });

  it("reports an unmarked 401 as a sign-in proxy's refusal (#812)", async () => {
    const handler = vi.fn();
    onUnauthorized(handler);
    vi.spyOn(globalThis, "fetch").mockResolvedValue(
      new Response('{"error":"invalid_token"}', {
        status: 401,
        headers: { "WWW-Authenticate": 'Bearer realm="OAuth"' },
      }),
    );

    await apiFetch("/api/v1/vaults");

    expect(handler).toHaveBeenCalledExactlyOnceWith("proxy");
  });

  it("reports a redirect away from the API as a sign-in proxy's refusal (#812)", async () => {
    const handler = vi.fn();
    onUnauthorized(handler);
    // What a browser hands back for a redirect when fetch is told not to
    // follow it: no status, no headers, no way to read where it pointed.
    const redirect = new Response(null, { status: 200 });
    Object.defineProperty(redirect, "type", { value: "opaqueredirect" });
    const fetchSpy = vi.spyOn(globalThis, "fetch").mockResolvedValue(redirect);

    await apiFetch("/api/v1/vaults");

    expect(fetchSpy.mock.calls[0]?.[1]?.redirect).toBe("manual");
    expect(handler).toHaveBeenCalledExactlyOnceWith("proxy");
  });

  it("reports nothing for an admitted request", async () => {
    const handler = vi.fn();
    onUnauthorized(handler);
    vi.spyOn(globalThis, "fetch").mockResolvedValue(new Response("[]"));

    await apiFetch("/api/v1/vaults");

    expect(handler).not.toHaveBeenCalled();
  });

  it("keeps the trip on a page whose requests are partly admitted (#812)", async () => {
    window.history.replaceState(null, "", "/?hatchdoor-sign-in=1");
    takeSignInMarker();
    vi.spyOn(globalThis, "fetch")
      .mockResolvedValueOnce(new Response("{}"))
      .mockResolvedValueOnce(new Response("", { status: 401 }));

    await apiFetch("/api/startup-status");
    await apiFetch("/api/v1/vaults");

    expect(signInAlreadyTried()).toBe(true);
    resetProxySignIn();
  });
});
