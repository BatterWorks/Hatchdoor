import {
  act,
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
import { notifyUnauthorized, onSignedInAgain } from "./api/api";
import { LeaveDialog } from "./app/LeaveGuard";
import { forgetSignedInAs } from "./features/signing-in/signInApi";

const originalScrollIntoView = Element.prototype.scrollIntoView;

afterEach(() => {
  cleanup();
  Element.prototype.scrollIntoView = originalScrollIntoView;
  resetAppReloadHolds();
  window.localStorage.clear();
  forgetSignedInAs();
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

type Answer = () => Response | Promise<Response>;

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
        (await answers[to]?.()) ??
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

const refusedWith = (code: string, error: string, more = {}): Answer => {
  return () =>
    new Response(JSON.stringify({ code, error, ...more }), {
      status: 401,
      headers: { "X-Hatchdoor-Auth": "required" },
    });
};
const CODE_NEEDED = refusedWith("authenticator_code_needed", "Send a code.");
const WRONG_CODE = refusedWith(
  "wrong_authenticator_code",
  "That code isn't right, or it just changed.",
);
const KEY = "GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ";
const ADDRESS = `otpauth://totp/Hatchdoor:lotte?secret=${KEY}&issuer=Hatchdoor`;
const PHONE_NEEDED = refusedWith("authenticator_setup_needed", "Add a key.", {
  authenticator: { key: KEY, address: ADDRESS, scan: ["10", "01"] },
});

/** A server that answers one address with each of `answers` in turn, and
 * then goes on with the last. */
function inTurn(...answers: Answer[]): Answer {
  let next = 0;
  return () => answers[Math.min(next++, answers.length - 1)]();
}

/** The screen is `width` pixels wide. */
function screenIs(width: number) {
  vi.spyOn(window, "matchMedia").mockImplementation((query) => {
    const limit = Number(/max-width: (\d+)px/.exec(query)?.[1] ?? 0);
    return {
      matches: width <= limit,
      media: query,
      addEventListener: () => {},
      removeEventListener: () => {},
    } as unknown as MediaQueryList;
  });
}
const SIGNED_IN: Answer = () =>
  json({ state: "signed_in", person: { sign_in_name: "lotte", admin: true } });

const MODEL_BUTTON = { name: "Accept terms and set up Gemma" };

function openApp() {
  mocks.useVaultCollection.mockReturnValue(collection);
  render(
    <MemoryRouter>
      <App />
    </MemoryRouter>,
  );
}

/** Open the app and have Hatchdoor refuse what it asks for. */
async function openRefused() {
  mocks.acceptGemma.mockImplementation(() => notifyUnauthorized());
  openApp();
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

describe("the second step (#1035)", () => {
  async function typePassword() {
    await openRefused();
    await screen.findByLabelText("Sign-in name");
    type("Sign-in name", "lotte");
    type("Password", "three brown foxes");
    press("Sign in");
  }

  it("asks for the code in a second box, which the sixth digit sends", async () => {
    const { sent } = serve({
      "GET /api/v1/session": SIGNED_OUT,
      "POST /api/v1/sign-in": inTurn(CODE_NEEDED, WRONG_CODE, SIGNED_IN),
    });
    await typePassword();
    expect(
      await screen.findByRole("heading", { name: "The code from your phone" }),
    ).toBeVisible();
    const field = screen.getByLabelText("Six digits");
    expect(field).toHaveFocus();
    expect(field).toHaveAttribute("autocomplete", "one-time-code");
    expect(screen.queryByRole("checkbox")).toBeNull();
    expect(screen.queryByRole("alert")).toBeNull();

    type("Six digits", "12345");
    press("Sign in");
    expect(screen.getByRole("alert")).toHaveTextContent(
      "Type the six digits your app shows.",
    );
    expect(sent).toHaveLength(1);

    type("Six digits", "123456");
    await waitFor(() =>
      expect(screen.getByRole("alert")).toHaveTextContent(
        "That code isn't right, or it just changed.",
      ),
    );
    expect(screen.getByLabelText("Six digits")).toHaveValue("");
    expect(screen.getByLabelText("Six digits")).toHaveFocus();

    type("Six digits", "654 321");
    expect(await screen.findByRole("button", MODEL_BUTTON)).toBeVisible();
    const body = {
      sign_in_name: "lotte",
      password: "three brown foxes",
      keep_signed_in: false,
    };
    expect(sent.map((each) => each.body)).toEqual([
      body,
      { ...body, authenticator_code: "123456" },
      { ...body, authenticator_code: "654321" },
    ]);
  });

  it("offers a way back to someone else, and help with a lost phone", async () => {
    serve({
      "GET /api/v1/session": SIGNED_OUT,
      "POST /api/v1/sign-in": CODE_NEEDED,
    });
    await typePassword();
    fireEvent.click(
      await screen.findByRole("button", { name: "Lost your phone?" }),
    );
    expect(
      screen.getByRole("button", { name: "How to get back in" }),
    ).toBeVisible();
    press("Sign in as someone else");
    expect(screen.getByLabelText("Sign-in name")).toHaveValue("");
    expect(screen.getByLabelText("Password")).toHaveValue("");
  });

  it("lets nobody else in while an answer is on its way", async () => {
    let arrive!: (answer: Response) => void;
    const late = new Promise<Response>((resolve) => (arrive = resolve));
    serve({
      "GET /api/v1/session": SIGNED_OUT,
      "POST /api/v1/sign-in": inTurn(CODE_NEEDED, () => late),
    });
    await typePassword();
    await screen.findByLabelText("Six digits");
    type("Six digits", "123456");
    press("Sign in as someone else");
    expect(screen.getByLabelText("Six digits")).toBeVisible();
    arrive(await SIGNED_IN());
    expect(await screen.findByRole("button", MODEL_BUTTON)).toBeVisible();
  });

  it("has someone without a code add their phone before anything else", async () => {
    screenIs(1200);
    const { sent } = serve({
      "GET /api/v1/session": SIGNED_OUT,
      "POST /api/v1/sign-in": inTurn(PHONE_NEEDED, WRONG_CODE, SIGNED_IN),
    });
    await typePassword();
    expect(
      await screen.findByRole("heading", { name: "One more thing, lotte" }),
    ).toBeVisible();
    expect(screen.getByLabelText("Six digits")).toHaveFocus();
    expect(
      screen.getByRole("img", {
        name: "Code to scan with your authenticator app",
      }),
    ).toBeVisible();
    // Two dark squares, inside the empty edge a camera needs.
    expect(document.querySelector(".access-scan path")).toHaveAttribute(
      "d",
      "M4 4h1v1h-1zM5 5h1v1h-1z",
    );
    expect(
      screen.queryByRole("link", { name: "Open my authenticator app" }),
    ).toBeNull();
    press("Can't scan it? Show the key");
    expect(
      screen.getByText("GEZD GNBV GY3T QOJQ GEZD GNBV GY3T QOJQ"),
    ).toBeVisible();

    type("Six digits", "123456");
    expect(sent).toHaveLength(1);
    press("Sign in");
    expect(await screen.findByRole("alert")).toHaveTextContent(
      "That code isn't right",
    );
    type("Six digits", "654321");
    press("Sign in");
    expect(await screen.findByRole("button", MODEL_BUTTON)).toBeVisible();
    expect(sent.at(-1)?.body).toMatchObject({
      authenticator_key: KEY,
      authenticator_code: "654321",
    });
  });

  it("puts the button that opens the app first on a phone", async () => {
    screenIs(390);
    const write = vi.fn(async () => {});
    vi.stubGlobal("navigator", {
      ...window.navigator,
      clipboard: { writeText: write },
    });
    try {
      serve({
        "GET /api/v1/session": SIGNED_OUT,
        "POST /api/v1/sign-in": PHONE_NEEDED,
      });
      await typePassword();
      expect(
        await screen.findByRole("link", { name: "Open my authenticator app" }),
      ).toHaveAttribute("href", ADDRESS);
      expect(
        screen.getByRole("heading", { name: "One more thing, lotte" }),
      ).toHaveFocus();
      press("Copy");
      expect(
        await screen.findByRole("button", { name: "Copied" }),
      ).toBeVisible();
      expect(write).toHaveBeenCalledWith(KEY);
      expect(screen.queryByRole("img")).toBeNull();
      press("Scan with another phone instead");
      expect(screen.getByRole("img")).toBeVisible();
    } finally {
      vi.unstubAllGlobals();
    }
  });
});

describe("a sign-in that ends over an edit (#1035)", () => {
  const holdEdit = (savesItself = true) =>
    holdAppReload("note:one", true, {
      note: "Garden plan",
      person: null,
      savesItself,
    });

  it("hides the note, names it, and gives it back after signing in", async () => {
    window.localStorage.setItem("hatchdoor.signedInAs", "lotte");
    const { sent } = serve({
      "GET /api/v1/session": SIGNED_OUT,
      "POST /api/v1/sign-in": inTurn(CODE_NEEDED, SIGNED_IN),
    });
    holdEdit();
    await openRefused();
    expect(
      await screen.findByRole("heading", { name: "Sign in again" }),
    ).toBeVisible();
    expect(
      screen.getByRole("main", { name: "Sign in again" }),
    ).toHaveTextContent(
      "Your sign-in ended, lotte. What you were writing in Garden plan is kept on this device and saves once you're back in.",
    );
    expect(screen.queryByLabelText("Sign-in name")).toBeNull();
    expect(screen.getByLabelText("Password")).toHaveFocus();
    const app = screen.getByText(MODEL_BUTTON.name);
    expect(app.closest("[inert]")).toHaveClass("is-hidden");

    press("Sign in");
    expect(screen.getByRole("alert")).toHaveTextContent("Type your password.");
    // The hidden note loses the focus, and with it the hold.
    holdAppReload("note:one", false);
    notifyUnauthorized();
    type("Password", "three brown foxes");
    press("Sign in");
    await screen.findByLabelText("Six digits");
    const back = vi.fn();
    const stop = onSignedInAgain(back);
    type("Six digits", "123456");
    await waitFor(() =>
      expect(screen.queryByLabelText("Six digits")).toBeNull(),
    );
    stop();
    expect(back).toHaveBeenCalledOnce();
    // The very same element: nothing under the page was thrown away.
    expect(screen.getByText(MODEL_BUTTON.name)).toBe(app);
    expect(app.closest("[inert], .is-hidden")).toBeNull();
    expect(sent[0].body).toMatchObject({ sign_in_name: "lotte" });
  });

  it("asks whose app it is while it still can", async () => {
    // A browser that kept no name: its cookie alone signed it in.
    const session = inTurn(SIGNED_IN, SIGNED_OUT);
    serve({ "GET /api/v1/session": session });
    openApp();
    await waitFor(() =>
      expect(window.localStorage.getItem("hatchdoor.signedInAs")).toBe("lotte"),
    );
    holdEdit();
    act(() => notifyUnauthorized());
    expect(
      await screen.findByRole("button", { name: "Not lotte?" }),
    ).toBeVisible();
  });

  it("names whoever began the edit, whoever signed in since", async () => {
    window.localStorage.setItem("hatchdoor.signedInAs", "bram");
    serve({ "GET /api/v1/session": SIGNED_OUT });
    holdAppReload("note:one", true, {
      note: "Garden plan",
      person: "lotte",
      savesItself: true,
    });
    await openRefused();
    expect(
      await screen.findByRole("button", { name: "Not lotte?" }),
    ).toBeVisible();
  });

  it("leaves the keys alone that the app under the page listens for", async () => {
    window.localStorage.setItem("hatchdoor.signedInAs", "lotte");
    serve({ "GET /api/v1/session": SIGNED_OUT });
    holdEdit();
    await openRefused();
    await screen.findByRole("heading", { name: "Sign in again" });
    const stay = vi.fn();
    render(
      <LeaveDialog
        message="Save?"
        onSave={stay}
        onLeave={stay}
        onStay={stay}
      />,
    );
    // Not prevented: Tab goes on, and Escape is for Help.
    expect(fireEvent.keyDown(document.body, { key: "Tab" })).toBe(true);
    expect(fireEvent.keyDown(document.body, { key: "Escape" })).toBe(true);
    expect(stay).not.toHaveBeenCalled();
  });

  it("does not promise a save that waits for the Save button", async () => {
    window.localStorage.setItem("hatchdoor.signedInAs", "lotte");
    serve({ "GET /api/v1/session": SIGNED_OUT });
    holdEdit(false);
    await openRefused();
    await screen.findByRole("heading", { name: "Sign in again" });
    expect(
      screen.getByRole("main", { name: "Sign in again" }),
    ).toHaveTextContent(
      "is kept on this device and is there once you're back in.",
    );
  });

  it("gives the note to nobody else", async () => {
    window.localStorage.setItem("hatchdoor.signedInAs", "bram");
    serve({
      "GET /api/v1/session": SIGNED_OUT,
      "POST /api/v1/sign-in": SIGNED_IN,
    });
    holdEdit();
    await openRefused();
    fireEvent.click(await screen.findByRole("button", { name: "Not bram?" }));
    // Gone already, before anyone else can be signed in over it.
    expect(screen.queryByText(MODEL_BUTTON.name)).toBeNull();
    const back = vi.fn();
    const stop = onSignedInAgain(back);
    type("Sign-in name", "lotte");
    type("Password", "three brown foxes");
    press("Sign in");
    expect(await screen.findByRole("button", MODEL_BUTTON)).toBeVisible();
    stop();
    expect(back).not.toHaveBeenCalled();
    expect(window.localStorage.getItem("hatchdoor.signedInAs")).toBe("lotte");
  });
});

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

  /** From the first box to the one with the digits. */
  async function toThePhone() {
    await screen.findByRole("heading", { name: "Set up this Hatchdoor" });
    type("Sign-in name", "lotte");
    press("Next");
    type("Password", "three brown foxes");
    press("Next");
    await screen.findByLabelText("Six digits");
  }

  async function finishWithDigits() {
    await screen.findByLabelText("Six digits");
    type("Six digits", "123456");
    press("Finish setup");
  }

  it("asks for a name, a password and a code, and opens the app", async () => {
    const common = () =>
      json(
        { code: "unusable", error: "Choose another.", field: "password" },
        422,
      );
    const { sent } = serve({
      "POST /api/v1/setup/check": LIVE,
      "POST /api/v1/setup": inTurn(common, PHONE_NEEDED, SIGNED_IN),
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

    expect(screen.getByText("Step 2 of 3")).toBeVisible();
    type("Password", "foxes");
    expect(
      screen.getByText("At least 8 characters. 3 more to go."),
    ).toBeVisible();
    press("Next");
    expect(screen.getByRole("alert")).toHaveTextContent(
      "Use at least 8 characters.",
    );
    type("Password", "football");
    expect(
      screen.getByText("At least 8 characters. Long enough."),
    ).toBeVisible();
    press("Next");
    expect(await screen.findByText("Choose another.")).toBeVisible();
    type("Password", "three brown foxes");
    press("Next");

    expect(await screen.findByText("Step 3 of 3")).toBeVisible();
    expect(
      screen.getByRole("heading", { name: "Add a code from your phone" }),
    ).toBeVisible();
    press("Finish setup");
    expect(screen.getByRole("alert")).toHaveTextContent(
      "Type the six digits your app shows.",
    );
    type("Six digits", "123456");
    fireEvent.click(screen.getByRole("checkbox"));
    press("Finish setup");

    expect(await screen.findByRole("button", MODEL_BUTTON)).toBeVisible();
    const chosen = {
      code: "the-code",
      sign_in_name: "lotte",
      password: "three brown foxes",
      keep_signed_in: false,
    };
    expect(sent.map((each) => each.body)).toEqual([
      { code: "the-code" },
      { ...chosen, password: "football" },
      chosen,
      {
        ...chosen,
        keep_signed_in: true,
        authenticator_key: KEY,
        authenticator_code: "123456",
      },
    ]);
  });

  it("keeps the key someone scanned when they go back and forth", async () => {
    const other = refusedWith("authenticator_setup_needed", "Add a key.", {
      authenticator: {
        key: "OTHER",
        address: ADDRESS.replace(KEY, "OTHER"),
        scan: ["1"],
      },
    });
    const { sent } = serve({
      "POST /api/v1/setup/check": LIVE,
      "POST /api/v1/setup": inTurn(PHONE_NEEDED, other, WRONG_CODE),
    });
    openSetup();
    await toThePhone();
    press("Back");
    expect(screen.getByLabelText("Password")).toHaveValue("three brown foxes");
    press("Next");
    await finishWithDigits();
    await screen.findByRole("alert");
    expect(sent.at(-1)?.body).toMatchObject({ authenticator_key: KEY });
  });

  it("opens the sign-in page when a setup went through but its answer was lost", async () => {
    let answer: Answer = PHONE_NEEDED;
    serve({
      "POST /api/v1/setup/check": LIVE,
      "POST /api/v1/setup": () => answer(),
      "GET /api/v1/session": SIGNED_OUT,
    });
    openSetup();
    await toThePhone();
    answer = () => new Response("", { status: 502 });
    await finishWithDigits();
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
    press("Next");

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
      press("Next");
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
