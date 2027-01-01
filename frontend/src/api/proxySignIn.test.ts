import { readFileSync } from "node:fs";
import { waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";

import {
  SIGN_IN_END,
  SIGN_IN_MARKER,
  resetProxySignIn,
  signInAddress,
  signInAlreadyTried,
  startProxySignIn,
  takeSignInMarker,
} from "./proxySignIn";

afterEach(() => {
  resetProxySignIn();
  window.sessionStorage.clear();
  window.history.replaceState(null, "", "/");
  vi.useRealTimers();
  vi.restoreAllMocks();
});

/** Leave for the proxy as the app does. jsdom cannot navigate, so the page
 * stays put, which is the case of a proxy that sends the browser back to an
 * address without the marker. */
function leaveForTheProxy() {
  vi.spyOn(console, "error").mockImplementation(() => {});
  startProxySignIn();
  resetProxySignIn();
}

describe("signInAddress", () => {
  it("marks the address with the trip, keeping its path, query and fragment", () => {
    expect(
      signInAddress(
        "a1",
        "https://notes.example/v/main/n/garden?view=read#pruning",
      ),
    ).toBe(
      "https://notes.example/v/main/n/garden?view=read&hatchdoor-sign-in=a1#pruning",
    );
  });

  it("marks an address that has no query", () => {
    expect(signInAddress("a1", "https://notes.example/")).toBe(
      "https://notes.example/?hatchdoor-sign-in=a1",
    );
  });
});

describe("takeSignInMarker", () => {
  it("removes the marker from the address and remembers the attempt", () => {
    window.history.replaceState(
      { kept: true },
      "",
      "/v/main/n/garden?view=read&hatchdoor-sign-in=1#pruning",
    );

    takeSignInMarker();

    expect(window.location.pathname).toBe("/v/main/n/garden");
    expect(window.location.search).toBe("?view=read");
    expect(window.location.hash).toBe("#pruning");
    expect(window.history.state).toEqual({ kept: true });
    expect(signInAlreadyTried()).toBe(true);
  });

  it("leaves an unmarked address alone", () => {
    window.history.replaceState(null, "", "/stats?view=read");

    takeSignInMarker();

    expect(window.location.pathname + window.location.search).toBe(
      "/stats?view=read",
    );
    expect(signInAlreadyTried()).toBe(false);
  });

  it("remembers a trip whose return dropped the marker", () => {
    leaveForTheProxy();
    window.history.replaceState(null, "", "/v/main/n/garden");

    takeSignInMarker();

    expect(signInAlreadyTried()).toBe(true);
  });

  it("forgets a trip that ended long ago", () => {
    vi.useFakeTimers({ toFake: ["Date"] });
    leaveForTheProxy();
    vi.setSystemTime(Date.now() + 5 * 60_000);

    takeSignInMarker();

    expect(signInAlreadyTried()).toBe(false);
  });

  it("counts a trip once, so a later reload starts afresh", () => {
    leaveForTheProxy();
    takeSignInMarker();
    resetProxySignIn();

    takeSignInMarker();

    expect(signInAlreadyTried()).toBe(false);
  });

  it("still guards with the marker alone when site data is blocked", () => {
    vi.spyOn(Storage.prototype, "getItem").mockImplementation(() => {
      throw new DOMException("blocked", "SecurityError");
    });
    vi.spyOn(Storage.prototype, "setItem").mockImplementation(() => {
      throw new DOMException("blocked", "SecurityError");
    });
    leaveForTheProxy();
    window.history.replaceState(null, "", "/?hatchdoor-sign-in=1");

    takeSignInMarker();

    expect(signInAlreadyTried()).toBe(true);
  });
});

describe("the service worker's trip", () => {
  /** A worker controlling the page, and every trip it was told had ended. */
  function controllingWorker() {
    const ended: unknown[] = [];
    vi.stubGlobal("navigator", {
      serviceWorker: {
        ready: Promise.resolve({
          active: { postMessage: (message: unknown) => ended.push(message) },
        }),
      },
    });
    return ended;
  }

  afterEach(() => {
    vi.unstubAllGlobals();
  });

  it("ends when the app loads at the marked address", async () => {
    const ended = controllingWorker();
    window.history.replaceState(null, "", "/?hatchdoor-sign-in=a1");

    takeSignInMarker();

    await waitFor(() =>
      expect(ended).toEqual([{ type: "hatchdoor-sign-in-end", id: "a1" }]),
    );
  });

  it("ends when the proxy dropped the marker on the way back", async () => {
    const ended = controllingWorker();
    leaveForTheProxy();
    const noted = window.sessionStorage.getItem("hatchdoor_sign_in_trip");
    window.history.replaceState(null, "", "/");

    takeSignInMarker();

    await waitFor(() =>
      expect(ended).toEqual([{ type: "hatchdoor-sign-in-end", id: noted }]),
    );
  });

  it("ends a slow trip that no longer counts as an attempt", async () => {
    vi.useFakeTimers({ toFake: ["Date"] });
    const ended = controllingWorker();
    leaveForTheProxy();
    vi.setSystemTime(Date.now() + 2 * 60_000);

    takeSignInMarker();

    expect(signInAlreadyTried()).toBe(false);
    await waitFor(() => expect(ended).toHaveLength(1));
  });

  it("is left alone by an ordinary load", async () => {
    const ended = controllingWorker();

    takeSignInMarker();
    await Promise.resolve();

    expect(ended).toEqual([]);
  });

  it("is told apart from a trip another tab starts", () => {
    vi.useFakeTimers({ toFake: ["Date"] });
    leaveForTheProxy();
    const first = window.sessionStorage.getItem("hatchdoor_sign_in_trip");
    leaveForTheProxy();

    expect(window.sessionStorage.getItem("hatchdoor_sign_in_trip")).not.toBe(
      first,
    );
  });

  it("goes by the names the worker's script uses", () => {
    const script = readFileSync(
      `${import.meta.dirname}/../../public/sign-in-trip.js`,
      "utf8",
    );
    expect(script).toContain(`const SIGN_IN_MARKER = "${SIGN_IN_MARKER}";`);
    expect(script).toContain(`const SIGN_IN_END = "${SIGN_IN_END}";`);
  });
});
