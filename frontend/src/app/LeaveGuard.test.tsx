import {
  startTransition,
  useContext,
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
} from "react";
import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
} from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import {
  createMemoryRouter,
  Link,
  MemoryRouter,
  RouterProvider,
  UNSAFE_DataRouterStateContext as RouterState,
} from "react-router-dom";

import {
  LeaveGuard,
  LeaveGuardProvider,
  type LeaveSaveAnswer,
} from "./LeaveGuard";

function renderGuarded(props: {
  when: boolean;
  onSave?: () => Promise<LeaveSaveAnswer>;
  onDiscard?: () => void;
  keepsWork?: boolean;
}) {
  const router = createMemoryRouter(
    [
      {
        path: "/work",
        element: (
          <LeaveGuardProvider>
            <LeaveGuard
              when={props.when}
              message="Something is not saved yet."
              onSave={props.onSave ?? (async () => true)}
              onDiscard={props.onDiscard}
              keepsWork={
                props.keepsWork
                  ? (next, current) => next.pathname === current.pathname
                  : undefined
              }
            />
            <Link to="/elsewhere">Away</Link>
            <Link to="/work?page=two">Same page</Link>
          </LeaveGuardProvider>
        ),
      },
      { path: "/elsewhere", element: <p>Elsewhere</p> },
    ],
    { initialEntries: ["/work"] },
  );
  render(<RouterProvider router={router} />);
  return router;
}

describe("LeaveGuard (#844)", () => {
  afterEach(cleanup);

  it("lets a navigation through when nothing is unsaved", async () => {
    renderGuarded({ when: false });
    fireEvent.click(screen.getByRole("link", { name: "Away" }));
    expect(await screen.findByText("Elsewhere")).toBeInTheDocument();
  });

  it("holds the navigation and opens on Stay, which keeps the page", async () => {
    const router = renderGuarded({ when: true });
    fireEvent.click(screen.getByRole("link", { name: "Away" }));

    const dialog = await screen.findByRole("dialog", {
      name: "Unsaved changes",
    });
    expect(dialog).toHaveTextContent("Something is not saved yet.");
    const stay = screen.getByRole("button", { name: "Stay" });
    expect(stay).toHaveFocus();

    fireEvent.click(stay);
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(router.state.location.pathname).toBe("/work");
  });

  it("drops the work and leaves on Leave without saving", async () => {
    const onDiscard = vi.fn();
    renderGuarded({ when: true, onDiscard });
    fireEvent.click(screen.getByRole("link", { name: "Away" }));
    fireEvent.click(
      await screen.findByRole("button", { name: "Leave without saving" }),
    );

    expect(await screen.findByText("Elsewhere")).toBeInTheDocument();
    expect(onDiscard).toHaveBeenCalledTimes(1);
  });

  it("leaves after a save that went through", async () => {
    const onSave = vi.fn(async () => true);
    renderGuarded({ when: true, onSave });
    fireEvent.click(screen.getByRole("link", { name: "Away" }));
    fireEvent.click(
      await screen.findByRole("button", { name: "Save and leave" }),
    );

    expect(await screen.findByText("Elsewhere")).toBeInTheDocument();
    expect(onSave).toHaveBeenCalledTimes(1);
  });

  it("keeps the page when the save did not go through", async () => {
    const router = renderGuarded({ when: true, onSave: async () => false });
    fireEvent.click(screen.getByRole("link", { name: "Away" }));
    fireEvent.click(
      await screen.findByRole("button", { name: "Save and leave" }),
    );

    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(router.state.location.pathname).toBe("/work");
  });

  it.each([
    [
      "Stay",
      () => fireEvent.click(screen.getByRole("button", { name: "Stay" })),
    ],
    ["Escape", () => fireEvent.keyDown(document, { key: "Escape" })],
    [
      "a save that did not go through",
      () =>
        fireEvent.click(screen.getByRole("button", { name: "Save and leave" })),
    ],
  ])("gives the focus back after %s (#881)", async (_name, stay) => {
    renderGuarded({ when: true, onSave: async () => false });
    const link = screen.getByRole("link", { name: "Away" });
    link.focus();
    fireEvent.click(link);
    await screen.findByRole("dialog");
    expect(link).not.toHaveFocus();

    stay();
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(link).toHaveFocus();
  });

  it("lets the page act on a refused save once the question is closed (#881)", async () => {
    const act = vi.fn(() => {
      expect(screen.queryByRole("dialog")).toBeNull();
      void router.navigate("/work?page=two");
    });
    // The page's own move keeps the work, so it is not held in its turn.
    const router = renderGuarded({
      when: true,
      keepsWork: true,
      onSave: async () => act,
    });
    fireEvent.click(screen.getByRole("link", { name: "Away" }));
    fireEvent.click(
      await screen.findByRole("button", { name: "Save and leave" }),
    );

    await waitFor(() => expect(router.state.location.search).toBe("?page=two"));
    expect(act).toHaveBeenCalledTimes(1);
    expect(screen.queryByRole("dialog")).toBeNull();
  });

  it("does not ask for a move that keeps the work", async () => {
    const router = renderGuarded({ when: true, keepsWork: true });
    fireEvent.click(screen.getByRole("link", { name: "Same page" }));

    await waitFor(() => expect(router.state.location.search).toBe("?page=two"));
    expect(screen.queryByRole("dialog")).toBeNull();
  });

  it("does not take Escape for an answer while the save runs", async () => {
    let finish: ((saved: boolean) => void) | undefined;
    const router = renderGuarded({
      when: true,
      onSave: () => new Promise((resolve) => (finish = resolve)),
    });
    fireEvent.click(screen.getByRole("link", { name: "Away" }));
    fireEvent.click(
      await screen.findByRole("button", { name: "Save and leave" }),
    );
    fireEvent.keyDown(document, { key: "Escape" });
    expect(screen.getByRole("button", { name: "Saving..." })).toBeDisabled();
    expect(router.state.location.pathname).toBe("/work");

    finish!(true);
    expect(await screen.findByText("Elsewhere")).toBeInTheDocument();
  });

  it("asks nothing when the work is saved before the question is drawn (#886)", async () => {
    let saved: () => void;
    function Work() {
      const [when, setWhen] = useState(true);
      saved = () => setWhen(false);
      return (
        <LeaveGuard
          when={when}
          message="Something is not saved yet."
          onSave={async () => true}
        />
      );
    }
    const router = createMemoryRouter(
      [
        {
          path: "/work",
          element: (
            <LeaveGuardProvider>
              <Work />
            </LeaveGuardProvider>
          ),
        },
        { path: "/elsewhere", element: <p>Elsewhere</p> },
      ],
      { initialEntries: ["/work"] },
    );
    render(<RouterProvider router={router} />);
    await act(async () => {
      void router.navigate("/elsewhere");
      saved();
    });

    expect(screen.queryByRole("dialog")).toBeNull();
    expect(screen.getByText("Elsewhere")).toBeInTheDocument();
  });

  it.each([
    ["let through", "/work?page=two"],
    ["held too", "/third"],
  ])(
    "follows a newer move, %s, over the one it was about to let go (#886)",
    async (_name, newer) => {
      let saved: () => void;
      let mounts = 0;
      function Work() {
        const [when, setWhen] = useState(true);
        // Drawn together with the held move, so the guard the router asks about
        // the newer one still holds.
        saved = () => startTransition(() => setWhen(false));
        // Moves on as the held move is drawn, before the guard lets that one go.
        const state = useContext(RouterState);
        const moved = useRef(false);
        useEffect(() => {
          mounts += 1;
        }, []);
        const blocked = [...(state?.blockers.values() ?? [])].some(
          (blocker) => blocker.state === "blocked",
        );
        useLayoutEffect(() => {
          if (!blocked || moved.current) return;
          moved.current = true;
          void router.navigate(newer);
        }, [blocked]);
        return (
          <LeaveGuard
            when={when}
            message="Something is not saved yet."
            keepsWork={(next, current) => next.pathname === current.pathname}
            onSave={async () => true}
          />
        );
      }
      const router = createMemoryRouter(
        [
          {
            path: "/work",
            element: (
              <LeaveGuardProvider>
                <Work />
              </LeaveGuardProvider>
            ),
          },
          { path: "/elsewhere", element: <p>Elsewhere</p> },
          { path: "/third", element: <p>Third</p> },
        ],
        { initialEntries: ["/work"] },
      );
      render(<RouterProvider router={router} />);
      await act(async () => {
        void router.navigate("/elsewhere");
        saved();
      });

      const { pathname, search } = router.state.location;
      expect(`${pathname}${search}`).toBe(newer);
      expect(screen.queryByText("Elsewhere")).toBeNull();
      // Letting the old move go makes the router throw, and the page starts over.
      expect(mounts).toBe(1);
    },
  );

  it("goes with a move made the moment the last question closed (#886)", async () => {
    renderGuarded({ when: true });
    const leave = () =>
      fireEvent.click(screen.getByRole("link", { name: "Away" }));
    leave();
    const stay = await screen.findByRole("button", { name: "Stay" });
    // An observer hears of the closed dialog before React runs the effects
    // that follow it, which is the instant this is about.
    const closed = new Promise<void>((resolve) => {
      const observer = new MutationObserver(() => {
        if (document.querySelector("[role=dialog]")) return;
        observer.disconnect();
        leave();
        resolve();
      });
      observer.observe(document.body, { childList: true, subtree: true });
    });
    // Outside `act`, which would run those effects at once.
    stay.click();
    await waitFor(() => closed);

    fireEvent.click(
      await screen.findByRole("button", { name: "Save and leave" }),
    );
    expect(await screen.findByText("Elsewhere")).toBeInTheDocument();
  });

  it("stays out of the way under a router that cannot hold a navigation", () => {
    render(
      <MemoryRouter>
        <LeaveGuard
          when={true}
          message="Something is not saved yet."
          onSave={async () => true}
        />
        <p>Rendered</p>
      </MemoryRouter>,
    );
    expect(screen.getByText("Rendered")).toBeInTheDocument();
  });
});
