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

import { useRunningSave } from "../hooks/useRunningSave";
import {
  LeaveDialog,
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
    await waitFor(() => expect(stay).toHaveFocus());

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
    // React gives the focus back a moment after the dialog has gone.
    await waitFor(() => expect(link).toHaveFocus());
    expect(screen.queryByRole("dialog")).toBeNull();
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

  describe("around a save the page started itself (#973)", () => {
    const onSave = vi.fn<() => Promise<LeaveSaveAnswer>>();
    let setWork: (work: string | null) => void;
    let answer: (saved: LeaveSaveAnswer) => void;

    /** A page with unsaved work and a Save button, whose save ends when
     * `answer` is called. */
    function Work() {
      const [work, set] = useState<string | null>("One thing");
      const [runningSave, trackSave] = useRunningSave();
      setWork = set;
      return (
        <LeaveGuardProvider>
          <LeaveGuard
            when={work !== null}
            message={`${work} is not saved yet.`}
            runningSave={runningSave}
            onSave={onSave}
          />
          <button
            onClick={() =>
              void trackSave(
                new Promise<LeaveSaveAnswer>((resolve) => (answer = resolve)),
              )
            }
          >
            Save
          </button>
        </LeaveGuardProvider>
      );
    }

    function renderWork() {
      onSave.mockReset().mockResolvedValue(true);
      const router = createMemoryRouter(
        [
          { path: "/work", element: <Work /> },
          { path: "/elsewhere", element: <p>Elsewhere</p> },
          { path: "/third", element: <p>Third</p> },
        ],
        { initialEntries: ["/work"] },
      );
      render(<RouterProvider router={router} />);
      return router;
    }
    const click = (name: string) =>
      fireEvent.click(screen.getByRole("button", { name }));

    it("lets a held move go when nothing is left to save", async () => {
      const router = renderWork();
      void router.navigate("/elsewhere");
      await screen.findByRole("dialog");
      act(() => setWork(null));

      expect(await screen.findByText("Elsewhere")).toBeInTheDocument();
      expect(screen.queryByRole("dialog")).toBeNull();
      expect(onSave).not.toHaveBeenCalled();
    });

    it("goes with the running save, and sends nothing of its own", async () => {
      const router = renderWork();
      click("Save");
      void router.navigate("/elsewhere");
      const dialog = await screen.findByRole("dialog");
      expect(screen.getByRole("button", { name: "Stay" })).toBeDisabled();
      // React moves the focus a moment after it has drawn the dialog.
      await waitFor(() => expect(dialog).toHaveFocus());
      // The work can go a moment before the save answers.
      act(() => setWork(null));
      expect(dialog).toHaveTextContent("One thing is not saved yet.");
      expect(router.state.location.pathname).toBe("/work");
      answer(true);

      expect(await screen.findByText("Elsewhere")).toBeInTheDocument();
      expect(onSave).not.toHaveBeenCalled();
    });

    it("asks about what the running save left unsaved", async () => {
      const router = renderWork();
      click("Save");
      void router.navigate("/elsewhere");
      const dialog = await screen.findByRole("dialog");
      act(() => setWork("Another thing"));
      answer(true);

      const stay = screen.getByRole("button", { name: "Stay" });
      await waitFor(() => expect(stay).toBeEnabled());
      expect(dialog).toHaveTextContent("Another thing is not saved yet.");
      await waitFor(() => expect(stay).toHaveFocus());
      expect(router.state.location.pathname).toBe("/work");
      expect(onSave).not.toHaveBeenCalled();
      click("Save and leave");
      expect(await screen.findByText("Elsewhere")).toBeInTheDocument();
      expect(onSave).toHaveBeenCalledTimes(1);
    });

    it("stays when the running save is refused, and asks again on the next move", async () => {
      const router = renderWork();
      const why = vi.fn();
      click("Save");
      void router.navigate("/elsewhere");
      await screen.findByRole("dialog");
      // Never drawn as a question to answer on its way out.
      let answerable = false;
      const observer = new MutationObserver(() => {
        answerable ||= !!document.querySelector(
          "[role=dialog] button:not([disabled])",
        );
      });
      observer.observe(document.body, {
        attributes: true,
        childList: true,
        subtree: true,
      });
      answer(why);
      await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
      observer.disconnect();
      expect(answerable).toBe(false);
      await waitFor(() => expect(why).toHaveBeenCalledTimes(1));
      expect(router.state.location.pathname).toBe("/work");

      void router.navigate("/elsewhere");
      await screen.findByRole("dialog");
      expect(screen.getByRole("button", { name: "Stay" })).toBeEnabled();
    });

    it.each(["Save", "Save and leave"])(
      "goes where the newest move leads once %s has ended",
      async (save) => {
        const router = renderWork();
        onSave.mockImplementation(
          () => new Promise((resolve) => (answer = resolve)),
        );
        if (save === "Save") click(save);
        void router.navigate("/elsewhere");
        await screen.findByRole("dialog");
        if (save !== "Save") click(save);
        await act(async () => router.navigate("/third"));
        act(() => setWork(null));
        answer(true);

        expect(await screen.findByText("Third")).toBeInTheDocument();
        expect(screen.queryByText("Elsewhere")).toBeNull();
      },
    );
  });

  describe("has the keyboard to itself (#973)", () => {
    const tab = (shiftKey = false) =>
      fireEvent.keyDown(document.activeElement!, { key: "Tab", shiftKey });
    const inFront = (name: string) =>
      screen.getAllByRole("button", { name }).at(-1)!;
    const question = (onStay = () => {}) => (
      <LeaveDialog
        message="Something is not saved yet."
        onSave={() => {}}
        onLeave={() => {}}
        onStay={onStay}
      />
    );

    it("over a question that was open already", () => {
      const behind = vi.fn();
      const front = vi.fn();
      const view = render(<>{question(behind)}</>);
      view.rerender(
        <>
          {question(behind)}
          <div>{question(front)}</div>
        </>,
      );
      expect(inFront("Stay")).toHaveFocus();
      tab();
      expect(inFront("Save and leave")).toHaveFocus();
      tab(true);
      expect(inFront("Stay")).toHaveFocus();
      fireEvent.keyDown(document.activeElement!, { key: "Escape" });
      expect(front).toHaveBeenCalledTimes(1);
      expect(behind).not.toHaveBeenCalled();
    });

    it("and keeps the app's shortcuts from acting behind it", () => {
      const shortcut = vi.fn();
      window.addEventListener("keydown", shortcut);
      const view = render(question());
      fireEvent.keyDown(document.activeElement!, { key: "k", ctrlKey: true });
      expect(shortcut).not.toHaveBeenCalled();
      view.unmount();
      fireEvent.keyDown(document.body, { key: "k", ctrlKey: true });
      expect(shortcut).toHaveBeenCalledTimes(1);
      window.removeEventListener("keydown", shortcut);
    });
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
