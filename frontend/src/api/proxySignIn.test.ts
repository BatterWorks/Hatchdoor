import { afterEach, describe, expect, it, vi } from "vitest";

import {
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
  it("marks the address while keeping its path, query and fragment", () => {
    expect(
      signInAddress("https://notes.example/v/main/n/garden?view=read#pruning"),
    ).toBe(
      "https://notes.example/v/main/n/garden?view=read&hatchdoor-sign-in=1#pruning",
    );
  });

  it("marks an address that has no query", () => {
    expect(signInAddress("https://notes.example/")).toBe(
      "https://notes.example/?hatchdoor-sign-in=1",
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
