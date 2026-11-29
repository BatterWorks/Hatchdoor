// Loaded by the generated service worker, ahead of Workbox (`importScripts` in
// vite.config.ts), so it sees a navigation first.
//
// A sign-in proxy may run its login through pages on Hatchdoor's own address,
// such as oauth2-proxy's `/oauth2/callback`. Workbox would answer those from
// the precached shell and the proxy would never see them (#814). The marked
// navigation that starts a trip (src/api/proxySignIn.ts) is noted here, and
// until that trip ends every navigation reaches the network. Outside a trip
// Workbox answers as if this script were not there.
(() => {
  // The same two names as in src/api/proxySignIn.ts, which a test holds.
  const SIGN_IN_MARKER = "hatchdoor-sign-in";
  const SIGN_IN_END = "hatchdoor-sign-in-end";
  // How long a trip counts when the app never loads again: long enough to
  // type a password and a second factor, short enough that an abandoned login
  // does not cost the installed app its offline start for long.
  const TRIP_LIMIT_MS = 5 * 60 * 1000;
  // The browser stops an idle worker while a reader is at the login page, so
  // the trips are saved where a restarted one finds them.
  const CACHE_NAME = "hatchdoor-sign-in";
  const CACHE_KEY = "/hatchdoor-sign-in-trips";

  // A trip's id, the marker's value, to when it stops counting. One per tab:
  // a tab that is back must not end the trip another tab is still on.
  const trips = new Map();
  let restored = false;
  let restoring = restore();
  let saving = restoring;

  async function restore() {
    try {
      const saved = await caches.match(CACHE_KEY, { cacheName: CACHE_NAME });
      for (const [id, until] of saved ? await saved.json() : []) {
        if (!trips.has(id)) {
          trips.set(id, until);
        }
      }
    } catch {
      // Site data blocked: trips last as long as this worker does.
    }
    restored = true;
  }

  // One write at a time, in order, each of what is true when it runs.
  function save() {
    saving = saving.then(async () => {
      try {
        const cache = await caches.open(CACHE_NAME);
        await (underway()
          ? cache.put(CACHE_KEY, new Response(JSON.stringify([...trips])))
          : cache.delete(CACHE_KEY));
      } catch {
        // As above.
      }
    });
    return saving;
  }

  /** Whether any trip still counts. Drops those that do not. */
  function underway() {
    const now = Date.now();
    for (const [id, until] of trips) {
      const left = until - now;
      // More than the limit means the clock was set back since.
      if (!(left > 0 && left <= TRIP_LIMIT_MS)) {
        trips.delete(id);
      }
    }
    return trips.size > 0;
  }

  self.addEventListener("fetch", (event) => {
    if (event.request.mode !== "navigate") {
      return;
    }
    const id = new URL(event.request.url).searchParams.get(SIGN_IN_MARKER);
    if (id !== null) {
      // Workbox's denylist leaves this one to the network.
      // Loading it again does not extend the trip.
      if (!(underway() && trips.has(id))) {
        trips.set(id, Date.now() + TRIP_LIMIT_MS);
      }
      event.waitUntil(save());
      return;
    }
    if (underway()) {
      // No listener answers it, so the browser asks the network.
      event.stopImmediatePropagation();
      return;
    }
    if (restored) {
      return;
    }
    // The worker has just started and does not know yet. Workbox must be
    // answered for now or never, so its answer is held until the trips are
    // read. It is only fetched past when one is underway.
    const respondWith = event.respondWith.bind(event);
    event.respondWith = (shell) =>
      respondWith(
        restoring.then(() => (underway() ? fetch(event.request) : shell)),
      );
  });

  // An updated worker read the trips when it was installing. The one before it
  // may have noted or ended some since.
  self.addEventListener("activate", (event) => {
    restoring = saving.then(() => {
      trips.clear();
      restored = false;
      return restore();
    });
    saving = restoring;
    event.waitUntil(restoring);
  });

  self.addEventListener("message", (event) => {
    if (event.data?.type !== SIGN_IN_END) {
      return;
    }
    event.waitUntil(
      restoring.then(() => {
        if (trips.delete(event.data.id)) {
          return save();
        }
      }),
    );
  });
})();
