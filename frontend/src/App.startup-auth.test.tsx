import {
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
  within,
} from "@testing-library/react";
import { MemoryRouter } from "react-router-dom";
import { afterEach, describe, expect, it, vi } from "vitest";

const mocks = vi.hoisted(() => ({
  acceptGemma: vi.fn(),
  useVaultCollection: vi.fn(),
}));

vi.mock("./vaults", () => ({
  refreshVaultCollection: vi.fn(),
  useVaultCollection: mocks.useVaultCollection,
  useVaultProjection: () => ({
    slotFor: () => ({ kind: "count", count: 0 }),
    describeScope: () => null,
  }),
}));

vi.mock("./startup/useStartupStatus", () => ({
  useStartupStatus: () => ({
    status: { state: "terms_required" },
    connectionIssue: false,
    hasSteppedPastGate: false,
    acceptGemma: mocks.acceptGemma,
    declineGemma: vi.fn(),
    retryModelSetup: vi.fn(),
  }),
}));

import { App } from "./App";
import { holdAppReload, resetAppReloadHolds } from "./lib/reloadGuard";
import { notifyUnauthorized } from "./api/api";

const originalScrollIntoView = Element.prototype.scrollIntoView;

afterEach(() => {
  cleanup();
  Element.prototype.scrollIntoView = originalScrollIntoView;
  resetAppReloadHolds();
  vi.restoreAllMocks();
  mocks.acceptGemma.mockReset();
  mocks.useVaultCollection.mockReset();
});

const collection = {
  vaults: [{ enabled: true }],
  demoMode: false,
  loading: false,
  error: null,
  recovery: null,
  allVaults: [{ enabled: true }],
  registryRevision: 0,
  revision: null,
  noteCounts: {},
  refresh: vi.fn(),
};

const json = (body: unknown, status = 200) =>
  new Response(JSON.stringify(body), { status });

type Answer = () => Response;

/** The server: `answers` by "METHOD address", a page of the manual otherwise.
 * Returns the bodies sent, in order. */
function serve(answers: Record<string, Answer>) {
  const sent: { to: string; body: unknown }[] = [];
  const fetchMock = vi
    .spyOn(globalThis, "fetch")
    .mockImplementation(async (input, init) => {
      const to = `${init?.method ?? "GET"} ${String(input)}`;
      if (init?.body) {
        sent.push({ to, body: JSON.parse(String(init.body)) });
      }
      return (
        answers[to]?.() ??
        new Response(
          "# The manual\n\n## Open the setup link\n\n## Make a fresh setup link\n\n## You cannot sign in",
        )
      );
    });
  return { sent, fetchMock };
}

const REFUSED: Answer = () =>
  new Response(
    JSON.stringify({
      code: "wrong_name_or_password",
      error: "That sign-in name and password don't go together.",
    }),
    { status: 401, headers: { "X-Hatchdoor-Auth": "required" } },
  );
const SIGNED_OUT: Answer = () => json({ state: "signed_out" });
const SIGNED_IN: Answer = () =>
  json({ state: "signed_in", person: { sign_in_name: "lotte", admin: true } });

const MODEL_BUTTON = { name: "Accept terms and set up Gemma" };

/** Open the app and have Hatchdoor refuse what it asks for. */
async function openRefused() {
  mocks.useVaultCollection.mockReturnValue(collection);
  mocks.acceptGemma.mockImplementation(() => notifyUnauthorized());
  render(
    <MemoryRouter>
      <App />
    </MemoryRouter>,
  );
  fireEvent.click(await screen.findByRole("button", MODEL_BUTTON));
}

function openSetup(code = "the-code") {
  mocks.useVaultCollection.mockReturnValue(collection);
  render(
    <MemoryRouter initialEntries={[`/setup${code ? `#${code}` : ""}`]}>
      <App />
    </MemoryRouter>,
  );
}

const type = (label: string, value: string) =>
  fireEvent.change(screen.getByLabelText(label), { target: { value } });
const press = (name: string) =>
  fireEvent.click(screen.getByRole("button", { name }));

describe("signing in (#1034)", () => {
  it("replaces the app with the sign-in page, and starts it over after", async () => {
    const { sent } = serve({
      "GET /api/v1/session": SIGNED_OUT,
      "POST /api/v1/sign-in": SIGNED_IN,
    });
    await openRefused();

    expect(await screen.findByLabelText("Sign-in name")).toHaveFocus();
    expect(screen.queryByRole("button", MODEL_BUTTON)).toBeNull();
    type("Sign-in name", "lotte");
    type("Password", "three brown foxes");
    fireEvent.click(screen.getByRole("checkbox"));
    press("Sign in");

    expect(await screen.findByRole("button", MODEL_BUTTON)).toBeVisible();
    expect(screen.queryByLabelText("Sign-in name")).toBeNull();
    expect(sent).toEqual([
      {
        to: "POST /api/v1/sign-in",
        body: {
          sign_in_name: "lotte",
          password: "three brown foxes",
          keep_signed_in: true,
        },
      },
    ]);
  });

  it("says a name and password do not go together, and asks for the password again", async () => {
    const { sent } = serve({
      "GET /api/v1/session": SIGNED_OUT,
      "POST /api/v1/sign-in": REFUSED,
    });
    await openRefused();
    await screen.findByLabelText("Sign-in name");

    press("Sign in");
    expect(screen.getByRole("alert")).toHaveTextContent(
      "Type your sign-in name and your password.",
    );
    expect(sent).toEqual([]);

    type("Sign-in name", "lotte");
    type("Password", "a guess");
    press("Sign in");

    await waitFor(() =>
      expect(screen.getByRole("alert")).toHaveTextContent(
        "That sign-in name and password don't go together.",
      ),
    );
    expect(screen.getByLabelText("Sign-in name")).toHaveValue("lotte");
    expect(screen.getByLabelText("Password")).toHaveValue("");
    expect(screen.getByLabelText("Password")).toHaveFocus();
  });

  it("keeps an unsaved edit under the page, out of reach until signed in", async () => {
    serve({
      "GET /api/v1/session": SIGNED_OUT,
      "POST /api/v1/sign-in": SIGNED_IN,
    });
    holdAppReload("note:one", true);
    await openRefused();
    await screen.findByLabelText("Sign-in name");
    const app = screen.getByText(MODEL_BUTTON.name);
    expect(app.closest("[inert]")).not.toBeNull();

    type("Sign-in name", "lotte");
    type("Password", "three brown foxes");
    press("Sign in");

    await waitFor(() =>
      expect(screen.queryByLabelText("Sign-in name")).toBeNull(),
    );
    // The very same element: nothing under the page was thrown away.
    expect(screen.getByText(MODEL_BUTTON.name)).toBe(app);
    expect(app.closest("[inert]")).toBeNull();
  });

  it("lets the app back in once another tab has signed in", async () => {
    let session = SIGNED_OUT;
    serve({ "GET /api/v1/session": () => session() });
    await openRefused();
    await screen.findByLabelText("Sign-in name");

    session = SIGNED_IN;
    document.dispatchEvent(new Event("visibilitychange"));

    expect(await screen.findByRole("button", MODEL_BUTTON)).toBeVisible();
  });

  it("opens the manual above the page, signed out (#417)", async () => {
    const scrolled: string[] = [];
    Element.prototype.scrollIntoView = function (this: Element) {
      scrolled.push(this.id);
    };
    const { fetchMock } = serve({ "GET /api/v1/session": SIGNED_OUT });
    await openRefused();
    await screen.findByLabelText("Sign-in name");

    press("Can't sign in?");
    press("How to get back in");

    const help = screen.getByRole("complementary", { name: "Help" });
    expect(help).toHaveClass("is-above-dialogs");
    const heading = await within(help).findByRole("heading", {
      name: "You cannot sign in",
    });
    await waitFor(() => expect(scrolled).toContain(heading.id));

    press("Close this");
    expect(
      screen.queryByRole("button", { name: "How to get back in" }),
    ).toBeNull();
    fireEvent.click(
      within(screen.getByRole("main")).getByRole("button", { name: "Help" }),
    );
    await waitFor(() =>
      expect(fetchMock.mock.calls.at(-1)?.[0]).toBe("/docs/index.md"),
    );
  });

  it.each([
    ["not_set_up", "This Hatchdoor isn't set up yet"],
    ["damaged", "Nobody can sign in right now"],
  ])("says why nobody can sign in when it is %s", async (state, title) => {
    serve({ "GET /api/v1/session": () => json({ state }) });
    await openRefused();

    expect(await screen.findByRole("heading", { name: title })).toBeVisible();
    expect(screen.queryByLabelText("Password")).toBeNull();
  });
});

describe("the setup link (#1034)", () => {
  const LIVE: Answer = () => new Response(null, { status: 204 });
  const DEAD: Answer = () =>
    json({ code: "setup_link_dead", error: "This link is dead." }, 410);

  it("asks for a name, then a password, and opens the app", async () => {
    const { sent } = serve({
      "POST /api/v1/setup/check": LIVE,
      "POST /api/v1/setup": SIGNED_IN,
    });
    openSetup();

    expect(
      await screen.findByRole("heading", { name: "Set up this Hatchdoor" }),
    ).toBeVisible();
    press("Next");
    expect(screen.getByRole("alert")).toHaveTextContent(
      "Pick a sign-in name first.",
    );
    type("Sign-in name", "lotte k");
    press("Next");
    expect(screen.getByRole("alert")).toHaveTextContent(
      "A sign-in name has no spaces.",
    );
    type("Sign-in name", "lotte");
    press("Next");

    expect(screen.getByText("Step 2 of 2")).toBeVisible();
    type("Password", "foxes");
    expect(
      screen.getByText("At least 8 characters. 3 more to go."),
    ).toBeVisible();
    press("Finish setup");
    expect(screen.getByRole("alert")).toHaveTextContent(
      "Use at least 8 characters.",
    );
    type("Password", "three brown foxes");
    expect(
      screen.getByText("At least 8 characters. Long enough."),
    ).toBeVisible();
    press("Finish setup");

    expect(await screen.findByRole("button", MODEL_BUTTON)).toBeVisible();
    expect(sent).toEqual([
      { to: "POST /api/v1/setup/check", body: { code: "the-code" } },
      {
        to: "POST /api/v1/setup",
        body: {
          code: "the-code",
          sign_in_name: "lotte",
          password: "three brown foxes",
          keep_signed_in: false,
        },
      },
    ]);
  });

  it("opens the sign-in page when a setup went through but its answer was lost", async () => {
    let answer: Answer = () => new Response("", { status: 502 });
    serve({
      "POST /api/v1/setup/check": LIVE,
      "POST /api/v1/setup": () => answer(),
      "GET /api/v1/session": SIGNED_OUT,
    });
    openSetup();
    await screen.findByRole("heading", { name: "Set up this Hatchdoor" });
    type("Sign-in name", "lotte");
    press("Next");
    type("Password", "three brown foxes");
    press("Finish setup");
    expect(await screen.findByRole("alert")).toHaveTextContent(
      "Could not reach the Hatchdoor server.",
    );
    answer = DEAD;
    mocks.acceptGemma.mockImplementation(() => notifyUnauthorized());
    press("Finish setup");

    // The app starts, and the first thing it asks for is refused.
    fireEvent.click(await screen.findByRole("button", MODEL_BUTTON));
    expect(
      await screen.findByRole("heading", { name: "Sign in" }),
    ).toBeVisible();
  });

  it("goes back to the name when the server refuses it", async () => {
    serve({
      "POST /api/v1/setup/check": LIVE,
      "POST /api/v1/setup": () =>
        json(
          {
            code: "unusable",
            error: "Leave out the comma.",
            field: "sign_in_name",
          },
          422,
        ),
    });
    openSetup();
    await screen.findByRole("heading", { name: "Set up this Hatchdoor" });
    type("Sign-in name", "a,b");
    press("Next");
    type("Password", "three brown foxes");
    press("Finish setup");

    expect(await screen.findByRole("alert")).toHaveTextContent(
      "Leave out the comma.",
    );
    expect(screen.getByLabelText("Sign-in name")).toHaveValue("a,b");
  });

  it.each([
    ["before it is used", DEAD, LIVE],
    ["while it is used", LIVE, DEAD],
  ])("says a link no longer works %s", async (_, check, setup) => {
    serve({ "POST /api/v1/setup/check": check, "POST /api/v1/setup": setup });
    openSetup();
    if (check === LIVE) {
      await screen.findByRole("heading", { name: "Set up this Hatchdoor" });
      type("Sign-in name", "lotte");
      press("Next");
      type("Password", "three brown foxes");
      press("Finish setup");
    }

    expect(
      await screen.findByRole("heading", {
        name: "This setup link no longer works",
      }),
    ).toBeVisible();
  });

  it("offers to try again while the server is away", async () => {
    let answer: Answer = () => new Response("", { status: 502 });
    serve({ "POST /api/v1/setup/check": () => answer() });
    openSetup();

    const again = await screen.findByRole("button", { name: "Try again" });
    answer = LIVE;
    fireEvent.click(again);

    expect(await screen.findByLabelText("Sign-in name")).toBeVisible();
  });

  it("is an ordinary address of the app without a code, and on a demo", async () => {
    serve({ "POST /api/v1/setup/check": DEAD });
    openSetup("");
    expect(await screen.findByRole("button", MODEL_BUTTON)).toBeVisible();
    cleanup();

    // What a demo's server answers: its address serves the app, to a `GET`.
    serve({
      "POST /api/v1/setup/check": () => new Response("", { status: 405 }),
    });
    openSetup();
    expect(await screen.findByRole("button", MODEL_BUTTON)).toBeVisible();
    expect(
      screen.queryByRole("heading", { name: "Set up this Hatchdoor" }),
    ).toBeNull();
  });
});
