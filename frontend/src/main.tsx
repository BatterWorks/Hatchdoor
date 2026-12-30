import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import { createBrowserRouter, RouterProvider } from "react-router-dom";
import { registerSW } from "virtual:pwa-register";
import "katex/dist/katex.min.css";
import "./index.css";
import App from "./App";
import { takeSignInMarker } from "./api/proxySignIn";
import { AppErrorBoundary } from "./app/AppErrorBoundary";
import { LeaveGuardProvider } from "./app/LeaveGuard";
import { isAppReloadHeld, whenAppReloadReleased } from "./lib/reloadGuard";
import {
  clearLegacyNoteScopedBrowserState,
  safeRemoveItem,
} from "./lib/storage";
import { noteOwnReload } from "./lib/unattended";
import { collectLegacyHeldDrafts } from "./lib/writeDrafts";

const SW_UPDATE_INTERVAL_MS = 60 * 60 * 1000;

// Run once, synchronously, before the tree ever renders (#151): every
// component's first read of browser state and held drafts must already
// reflect the migration, regardless of which route mounts first.
collectLegacyHeldDrafts();
clearLegacyNoteScopedBrowserState();
// Hatchdoor 2.x kept its web token here, and nothing reads it any more.
safeRemoveItem("hatchdoor_web_token");
// Before the router reads the address: a page back from a sign-in proxy
// (#812) drops the marker that sent it there and remembers the trip.
takeSignInMarker();

registerSW({
  immediate: true,
  onRegisteredSW(_swUrl, registration) {
    if (!registration) {
      return;
    }

    const update = () => {
      // An update found now is an update activated now: the worker calls
      // `skipWaiting`/`clientsClaim`, so checking mid-edit is what schedules
      // the reload (#330). Coming back to the tab is one of the triggers, and
      // that is exactly the moment an unsaved block is sitting open.
      if (isAppReloadHeld()) {
        return;
      }
      // Rejects whenever the worker script cannot be fetched: every tick while
      // offline or while the server is down. Nothing to do about it here; the
      // next tick tries again (#332).
      registration.update().catch(() => {});
    };

    window.setInterval(update, SW_UPDATE_INTERVAL_MS);
    // Returning to the tab, or resuming the installed app, fires this on every
    // target. `focus` fires for the same return, so listening to it as well
    // only doubled the check (#332).
    document.addEventListener("visibilitychange", () => {
      if (document.visibilityState === "visible") {
        update();
      }
    });
  },
  // `autoUpdate` reloads the page itself the moment a new worker activates,
  // unless this hook takes the decision over. It does, so the reload waits for
  // the editor to let go (#330): a worker discovered by another tab, or
  // installed just before the hold was taken, still gets here.
  onNeedReload() {
    whenAppReloadReleased(() => {
      noteOwnReload();
      window.location.reload();
    });
  },
});

// One catch-all route: the app keeps drawing its own routes inside. The
// router is this kind, and not the plain one, because only it can hold a
// navigation back while a page asks about unsaved changes (#844).
const router = createBrowserRouter([
  {
    path: "*",
    element: (
      <LeaveGuardProvider>
        <App />
      </LeaveGuardProvider>
    ),
  },
]);

createRoot(document.getElementById("root")!).render(
  <StrictMode>
    {/* A render that throws degrades to a message, never a blank page (#339). */}
    <AppErrorBoundary>
      <RouterProvider router={router} />
    </AppErrorBoundary>
  </StrictMode>,
);
