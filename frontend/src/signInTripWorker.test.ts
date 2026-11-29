import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";

const source = readFileSync(
  `${import.meta.dirname}/../public/sign-in-trip.js`,
  "utf8",
);

// The script the generated service worker loads (#814), run as the browser
// runs it: on its own, ahead of Workbox, against a worker's global scope.

const ORIGIN = "https://notes.example";
const MINUTE = 60_000;

type FakeNavigation = { href: string; mode: string };

/** One browser profile: its Cache Storage outlives the workers started in it. */
function browser() {
  let saved: string | null = null;
  let now = 1_000_000;
  let blocked = false;
  const caches = {
    match: async () => {
      if (blocked) {
        throw new DOMException("blocked", "SecurityError");
      }
      return saved === null ? undefined : new Response(saved);
    },
    open: async () => {
      if (blocked) {
        throw new DOMException("blocked", "SecurityError");
      }
      return {
        put: async (_key: string, response: Response) => {
          saved = await response.text();
        },
        delete: async () => {
          saved = null;
          return true;
        },
      };
    },
  };

  function startWorker() {
    const listeners: Record<string, ((event: unknown) => void)[]> = {};
    const scope = {
      location: new URL(`${ORIGIN}/sw.js`),
      addEventListener: (type: string, listener: (event: unknown) => void) => {
        (listeners[type] ??= []).push(listener);
      },
    };
    new Function("self", "caches", "fetch", "Date", "Response", source)(
      scope,
      caches,
      async () => "network",
      { now: () => now },
      Response,
    );
    // Workbox's own listener, registered after ours: the precached shell for
    // any navigation its denylist does not match, and its caches for the rest.
    scope.addEventListener("fetch", (event) => {
      const { request, respondWith } = event as {
        request: FakeNavigation & { url: string };
        respondWith: (response: Promise<string>) => void;
      };
      if (request.mode !== "navigate") {
        respondWith.call(event, Promise.resolve("cache"));
      } else if (!/[?&]hatchdoor-sign-in=/.test(new URL(request.url).search)) {
        respondWith.call(event, Promise.resolve("shell"));
      }
    });
    const waits: Promise<unknown>[] = [];
    const settle = () => Promise.all(waits);

    /** Who answered: an event nobody responds to goes to the network. */
    async function open(path: string, mode = "navigate"): Promise<string> {
      let answer: Promise<unknown> = Promise.resolve("network");
      let stopped = false;
      const event = {
        request: { url: ORIGIN + path, mode },
        respondWith(response: Promise<unknown>) {
          answer = Promise.resolve(response);
        },
        stopImmediatePropagation() {
          stopped = true;
        },
        waitUntil: (work: Promise<unknown>) => waits.push(work),
      };
      for (const listener of listeners.fetch) {
        if (!stopped) {
          listener(event);
        }
      }
      return String(await answer);
    }

    async function endTrip(id: string) {
      for (const listener of listeners.message) {
        listener({
          data: { type: "hatchdoor-sign-in-end", id },
          waitUntil: (work: Promise<unknown>) => waits.push(work),
        });
      }
      await settle();
    }

    /** The browser puts this worker in charge, as after an update. */
    async function activate() {
      for (const listener of listeners.activate ?? []) {
        listener({
          waitUntil: (work: Promise<unknown>) => waits.push(work),
        });
      }
      await settle();
    }

    return { open, endTrip, activate, settle };
  }

  return {
    startWorker,
    advance: (ms: number) => {
      now += ms;
    },
    blockSiteData: () => {
      blocked = true;
    },
  };
}

describe("the service worker during a sign-in trip", () => {
  it("lets the proxy's own pages on this address reach the network", async () => {
    const worker = browser().startWorker();

    expect(await worker.open("/stats?hatchdoor-sign-in=a")).toBe("network");
    expect(await worker.open("/auth/start?rd=%2Fstats")).toBe("network");
    expect(await worker.open("/auth/callback?rd=%2Fstats")).toBe("network");
    expect(await worker.open("/stats")).toBe("network");
  });

  it("answers an ordinary navigation from the installed shell", async () => {
    const worker = browser().startWorker();

    expect(await worker.open("/stats")).toBe("shell");
    expect(await worker.open("/auth/start")).toBe("shell");
  });

  it("answers from the shell again once the app has loaded", async () => {
    const worker = browser().startWorker();
    await worker.open("/stats?hatchdoor-sign-in=a");

    await worker.endTrip("a");

    expect(await worker.open("/stats")).toBe("shell");
  });

  it("stays on the network for one tab's trip when another tab's ends", async () => {
    const worker = browser().startWorker();
    await worker.open("/stats?hatchdoor-sign-in=a");
    await worker.open("/graph?hatchdoor-sign-in=b");

    await worker.endTrip("a");
    expect(await worker.open("/auth/callback")).toBe("network");

    await worker.endTrip("b");
    expect(await worker.open("/graph")).toBe("shell");
  });

  it("gives up on a trip that never returns", async () => {
    const profile = browser();
    const worker = profile.startWorker();
    await worker.open("/stats?hatchdoor-sign-in=a");

    profile.advance(4 * MINUTE);
    expect(await worker.open("/auth/start")).toBe("network");
    // Navigating during the trip does not extend it.
    profile.advance(2 * MINUTE);
    expect(await worker.open("/auth/start")).toBe("shell");
  });

  it("does not start over when the marked address is loaded again", async () => {
    const profile = browser();
    const worker = profile.startWorker();
    await worker.open("/stats?hatchdoor-sign-in=a");

    profile.advance(4 * MINUTE);
    await worker.open("/stats?hatchdoor-sign-in=a");
    profile.advance(2 * MINUTE);

    expect(await worker.open("/auth/start")).toBe("shell");
  });

  it("forgets a trip that ended while an updated worker was installing", async () => {
    const profile = browser();
    const before = profile.startWorker();
    await before.open("/stats?hatchdoor-sign-in=a");
    await before.settle();
    const update = profile.startWorker();
    await before.endTrip("a");

    await update.activate();

    expect(await update.open("/stats")).toBe("shell");
  });

  it("knows a trip that started while an updated worker was installing", async () => {
    const profile = browser();
    const before = profile.startWorker();
    const update = profile.startWorker();
    await before.open("/stats?hatchdoor-sign-in=a");
    await before.settle();

    await update.activate();

    expect(await update.open("/auth/callback")).toBe("network");
  });

  it("knows the trip after the browser stopped and restarted the worker", async () => {
    const profile = browser();
    const before = profile.startWorker();
    await before.open("/stats?hatchdoor-sign-in=a");
    await before.settle();

    const after = profile.startWorker();
    expect(await after.open("/auth/callback?code=1")).toBe("network");
    expect(await after.open("/stats")).toBe("network");

    await after.endTrip("a");
    expect(await profile.startWorker().open("/stats")).toBe("shell");
  });

  it("gives up on a trip an earlier worker noted, too", async () => {
    const profile = browser();
    const before = profile.startWorker();
    await before.open("/stats?hatchdoor-sign-in=a");
    await before.settle();

    profile.advance(6 * MINUTE);

    expect(await profile.startWorker().open("/stats")).toBe("shell");
  });

  it("distrusts a noted trip when the clock was set back", async () => {
    const profile = browser();
    const before = profile.startWorker();
    await before.open("/stats?hatchdoor-sign-in=a");
    await before.settle();

    profile.advance(-60 * MINUTE);

    expect(await profile.startWorker().open("/stats")).toBe("shell");
  });

  it("ends a trip whose end is the restarted worker's first event", async () => {
    const profile = browser();
    const before = profile.startWorker();
    await before.open("/stats?hatchdoor-sign-in=a");
    await before.settle();

    const after = profile.startWorker();
    await after.endTrip("a");

    expect(await after.open("/stats")).toBe("shell");
    expect(await profile.startWorker().open("/stats")).toBe("shell");
  });

  it("still lets a trip through when the browser blocks site data", async () => {
    const profile = browser();
    profile.blockSiteData();
    const worker = profile.startWorker();

    expect(await worker.open("/stats")).toBe("shell");
    await worker.open("/stats?hatchdoor-sign-in=a");
    expect(await worker.open("/auth/start")).toBe("network");
    await worker.settle();
  });

  it("leaves every other request to the worker", async () => {
    const worker = browser().startWorker();
    await worker.open("/stats?hatchdoor-sign-in=a");

    expect(await worker.open("/assets/index.js", "cors")).toBe("cache");
    expect(await worker.open("/x?hatchdoor-sign-in=b", "cors")).toBe("cache");
    await worker.endTrip("a");
    expect(await worker.open("/stats")).toBe("shell");
  });
});
