import { StrictMode } from "react";
import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
  within,
} from "@testing-library/react";
import { MemoryRouter, useLocation } from "react-router-dom";
import { afterEach, describe, expect, it, vi } from "vitest";

const mocks = vi.hoisted(() => ({
  acceptGemma: vi.fn(),
  useVaultCollection: vi.fn(),
  reloadByItself: vi.fn(),
}));

vi.mock("./lib/unattended", async (importOriginal) => ({
  ...(await importOriginal<typeof import("./lib/unattended")>()),
  reloadByItself: mocks.reloadByItself,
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
import { SIGNED_IN_ID_KEY, TOKEN_OF_2X_KEY } from "./app/constants";
import { holdAppReload, resetAppReloadHolds } from "./lib/reloadGuard";
import { notifyUnauthorized, onSignedInAgain } from "./api/api";
import { LeaveDialog } from "./app/LeaveGuard";
import {
  forgetSignedInAs,
  readSession,
  signedOutHere,
  signOut,
} from "./features/signing-in/signInApi";
import { lastProofNews, noteProofNews } from "./features/signing-in";
import { appPerson, resetAppPerson } from "./lib/appPerson";
import { loadCreateDraft } from "./lib/writeDrafts";
import { runEffects } from "./test/timing";

const originalScrollIntoView = Element.prototype.scrollIntoView;

afterEach(() => {
  cleanup();
  Element.prototype.scrollIntoView = originalScrollIntoView;
  resetAppReloadHolds();
  window.localStorage.clear();
  forgetSignedInAs();
  resetAppPerson();
  vi.restoreAllMocks();
  mocks.reloadByItself.mockReset();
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
  unreadableVaults: [],
  listedForAdmin: false,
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

/** Too many wrong tries from here, for `wait` seconds more. */
const slowedDown = (wait: number): Answer => {
  return () =>
    new Response(
      JSON.stringify({ code: "too_many_tries", error: TOO_MANY_TRIES }),
      { status: 429, headers: { "Retry-After": String(wait) } },
    );
};
const TOO_MANY_TRIES =
  "Too many wrong tries. Wait a moment, then try again. Nobody gets locked out.";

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
const LOTTE = { id: "id-lotte", sign_in_name: "lotte", admin: true };
const SIGNED_IN: Answer = () => json({ state: "signed_in", person: LOTTE });

/** Somebody else than whom a link is for. */
const NORA_SIGNED_IN: Answer = () =>
  json({
    state: "signed_in",
    person: { id: "id-nora", sign_in_name: "nora", admin: true },
  });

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

/** Where the app is, for what is not on the screen. */
function Address() {
  const { pathname, hash } = useLocation();
  return <output data-testid="address">{pathname + hash}</output>;
}

const openSetup = (code?: string) => openLink("/setup", code);

function openLink(
  page: string,
  code = "the-code",
  wrapper?: typeof StrictMode,
) {
  mocks.useVaultCollection.mockReturnValue(collection);
  render(
    <MemoryRouter initialEntries={[`${page}${code ? `#${code}` : ""}`]}>
      <Address />
      <App />
    </MemoryRouter>,
    { wrapper },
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
      // The phone picks the app, and it can pick another one than theirs (#1055).
      expect(
        screen.getByText(
          "Nothing opens, or the wrong app? Copy this key and paste it in yours.",
        ),
      ).toBeVisible();
      await waitFor(() =>
        expect(
          screen.getByRole("heading", { name: "One more thing, lotte" }),
        ).toHaveFocus(),
      );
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

describe("a browser that becomes somebody else's (#1062)", () => {
  /** A page that loaded in the browser of the person with this id. */
  const loadedFor = (id: string) => {
    window.localStorage.setItem(SIGNED_IN_ID_KEY, id);
    resetAppPerson();
  };
  const inAnotherTab = (id: string | null) => {
    if (id === null) window.localStorage.removeItem(SIGNED_IN_ID_KEY);
    else window.localStorage.setItem(SIGNED_IN_ID_KEY, id);
    act(
      () =>
        void window.dispatchEvent(
          new StorageEvent("storage", { key: SIGNED_IN_ID_KEY }),
        ),
    );
  };

  it("loads the page again once somebody else signs in, and not for its own", async () => {
    loadedFor("id-lotte");
    serve({
      "GET /api/v1/session": SIGNED_OUT,
      "POST /api/v1/sign-in": SIGNED_IN,
    });
    await openRefused();
    await screen.findByLabelText("Sign-in name");
    type("Sign-in name", "lotte");
    type("Password", "three brown foxes");
    press("Sign in");
    expect(await screen.findByRole("button", MODEL_BUTTON)).toBeVisible();
    expect(mocks.reloadByItself).not.toHaveBeenCalled();
    cleanup();

    loadedFor("id-bram");
    await openRefused();
    await screen.findByLabelText("Sign-in name");
    type("Sign-in name", "lotte");
    type("Password", "three brown foxes");
    press("Sign in");
    await waitFor(() => expect(mocks.reloadByItself).toHaveBeenCalledOnce());
    expect(screen.queryByRole("button")).toBeNull();
  });

  it("takes the app off the screen when another tab signs somebody else in", async () => {
    loadedFor("id-bram");
    serve({ "GET /api/v1/session": () => new Response("", { status: 502 }) });
    openApp();
    await screen.findByRole("button", MODEL_BUTTON);
    // Signed out there: what this tab asks for next is refused, and that has
    // a page of its own.
    inAnotherTab(null);
    inAnotherTab("id-bram");
    expect(screen.getByRole("button", MODEL_BUTTON)).toBeVisible();
    expect(mocks.reloadByItself).not.toHaveBeenCalled();

    inAnotherTab("id-lotte");
    expect(screen.queryByRole("button")).toBeNull();
    expect(mocks.reloadByItself).toHaveBeenCalledOnce();
  });

  it("finds out about it when a page that slept is shown again", async () => {
    loadedFor("id-bram");
    serve({ "GET /api/v1/session": () => new Response("", { status: 502 }) });
    openApp();
    await screen.findByRole("button", MODEL_BUTTON);
    window.localStorage.setItem(SIGNED_IN_ID_KEY, "id-lotte");
    act(() => void document.dispatchEvent(new Event("visibilitychange")));
    expect(mocks.reloadByItself).toHaveBeenCalledOnce();
  });

  it("believes the server over what the browser remembers", async () => {
    loadedFor("id-bram");
    serve({ "GET /api/v1/session": SIGNED_IN });
    openApp();
    await waitFor(() => expect(mocks.reloadByItself).toHaveBeenCalledOnce());
  });

  it("does not hand a kept edit to somebody who got its writer's name", async () => {
    loadedFor("id-old-lotte");
    window.localStorage.setItem("hatchdoor.signedInAs", "lotte");
    serve({
      "GET /api/v1/session": SIGNED_OUT,
      "POST /api/v1/sign-in": SIGNED_IN,
    });
    holdAppReload("note:one", true, {
      note: "Plan",
      person: "lotte",
      savesItself: true,
    });
    await openRefused();
    await screen.findByLabelText("Password");
    type("Password", "three brown foxes");
    press("Sign in");
    await waitFor(() => expect(mocks.reloadByItself).toHaveBeenCalledOnce());
  });

  it("asks again who is signed in until it knows", async () => {
    vi.useFakeTimers({ shouldAdvanceTime: true });
    let session: Answer = () => new Response("", { status: 502 });
    serve({ "GET /api/v1/session": () => session() });
    openApp();
    await screen.findByRole("button", MODEL_BUTTON);
    expect(appPerson()).toBeNull();
    session = SIGNED_IN;
    await act(() => vi.advanceTimersByTimeAsync(5000));
    vi.useRealTimers();
    expect(appPerson()).toBe("id-lotte");
  });

  it("does not go by an answer from before somebody else signed in", async () => {
    loadedFor("id-lotte");
    const answers = [SIGNED_IN, () => json({ state: "signed_out" })];
    serve({
      "GET /api/v1/session": () => {
        window.localStorage.setItem(SIGNED_IN_ID_KEY, "id-bram");
        return answers.shift()!();
      },
    });
    expect(await readSession()).toEqual({ state: "signed_out" });
    expect(window.localStorage.getItem(SIGNED_IN_ID_KEY)).toBe("id-bram");
  });

  it("loads again when a refusal turns out to be somebody else's sign-in", async () => {
    loadedFor("id-bram");
    // No answer at first, as the page then only hears of it by the refusal.
    let session: Answer = () => new Response("", { status: 502 });
    serve({ "GET /api/v1/session": () => session() });
    openApp();
    await screen.findByRole("button", MODEL_BUTTON);
    session = SIGNED_IN;
    act(() => notifyUnauthorized());
    await waitFor(() => expect(mocks.reloadByItself).toHaveBeenCalledOnce());
    expect(screen.queryByRole("button")).toBeNull();
  });

  it("leaves the setup link before it loads again", async () => {
    loadedFor("id-bram");
    serve({
      "POST /api/v1/setup/check": () => new Response(null, { status: 204 }),
      "POST /api/v1/setup": SIGNED_IN,
    });
    const from: string[] = [];
    mocks.reloadByItself.mockImplementation(() =>
      from.push(screen.getByTestId("address").textContent ?? ""),
    );
    openSetup();
    await screen.findByRole("heading", { name: "Set up this Hatchdoor" });
    type("Sign-in name", "lotte");
    press("Next");
    type("Password", "three brown foxes");
    press("Next");
    await waitFor(() => expect(from).toEqual(["/"]));
  });

  it("gives drafts that name nobody to the person who turns out to be signed in", async () => {
    const draft = { folder: "Trips", name: "Lisbon", savedAt: 1 };
    window.localStorage.setItem(
      "hatchdoor:draft:create",
      JSON.stringify(draft),
    );
    serve({ "GET /api/v1/session": SIGNED_IN });
    openApp();
    await waitFor(() =>
      expect(window.localStorage.getItem("hatchdoor:draft:create")).toBeNull(),
    );
    expect(loadCreateDraft()).toEqual(draft);
    loadedFor("id-bram");
    expect(loadCreateDraft()).toBeNull();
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
    const { fetchMock } = serve({ "GET /api/v1/session": SIGNED_OUT });
    await openRefused();
    await screen.findByLabelText("Sign-in name");

    press("Can't sign in?");
    press("How to get back in");

    const help = screen.getByRole("complementary", { name: "Help" });
    expect(help).toHaveClass("is-above-dialogs");
    await waitFor(() =>
      expect(fetchMock.mock.calls.at(-1)?.[0]).toBe(
        "/docs/guides/how-to-get-back-in-when-you-are-locked-out.md",
      ),
    );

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
    // Going back leaves the complaint behind.
    press("Back");
    press("Next");
    expect(screen.queryByRole("alert")).toBeNull();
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

describe("after an update from 2.x (#1050)", () => {
  const UPDATED: Answer = () =>
    json({
      state: "not_set_up",
      old_web_token: true,
      agents_of_2x_until: new Date(
        Date.now() + 30 * 24 * 60 * 60 * 1000 - 60_000,
      ).toISOString(),
    });
  const WRONG = refusedWith("wrong_old_token", "That isn't the token.");
  const TRADED: Answer = () => json({ code: "a-fresh-code" });
  const LIVE: Answer = () => new Response(null, { status: 204 });
  const TRADE = "POST /api/v1/setup/old-token";
  const YOU_GO_FIRST =
    /and you go first\. This step is for the person who runs/;

  it("opens the setup page by itself in a browser that still holds the token", async () => {
    window.localStorage.setItem(TOKEN_OF_2X_KEY, "the-old-token");
    const { sent } = serve({
      "GET /api/v1/session": UPDATED,
      [TRADE]: TRADED,
      "POST /api/v1/setup/check": LIVE,
    });
    await openRefused();

    expect(await screen.findByText(YOU_GO_FIRST)).toBeVisible();
    expect(screen.getByText(/the access token you used/i)).toBeVisible();
    expect(
      screen.getByText(
        /they will be yours\. Your agents keep working for 30 days\./,
      ),
    ).toBeVisible();
    expect(screen.getByLabelText("Sign-in name")).toHaveFocus();
    expect(sent).toEqual([
      { to: TRADE, body: { token: "the-old-token" } },
      { to: "POST /api/v1/setup/check", body: { code: "a-fresh-code" } },
    ]);
  });

  it("says nothing of agents where there were none", async () => {
    window.localStorage.setItem(TOKEN_OF_2X_KEY, "the-old-token");
    serve({
      "GET /api/v1/session": () =>
        json({ state: "not_set_up", old_web_token: true }),
      [TRADE]: TRADED,
      "POST /api/v1/setup/check": LIVE,
    });
    await openRefused();

    expect(await screen.findByText(YOU_GO_FIRST)).toBeVisible();
    expect(screen.queryByText(/agents/)).toBeNull();
  });

  it("asks for the token in a browser that has none", async () => {
    const { sent } = serve({
      "GET /api/v1/session": UPDATED,
      [TRADE]: inTurn(WRONG, TRADED),
      "POST /api/v1/setup/check": LIVE,
    });
    await openRefused();

    expect(
      await screen.findByRole("heading", { name: "Hatchdoor was updated" }),
    ).toBeVisible();
    press("Open the setup page");
    expect(screen.getByRole("alert")).toHaveTextContent(
      "Type the old access token first.",
    );
    expect(sent).toEqual([]);
    type("Old access token", "a guess");
    press("Open the setup page");
    expect(await screen.findByText("That isn't the token.")).toBeVisible();
    type("Old access token", "the-old-token");
    press("Open the setup page");
    expect(await screen.findByText(YOU_GO_FIRST)).toBeVisible();
  });

  it("asks for it when the one in the browser is wrong, and forgets that one", async () => {
    window.localStorage.setItem(TOKEN_OF_2X_KEY, "an-older-one");
    serve({ "GET /api/v1/session": UPDATED, [TRADE]: WRONG });
    await openRefused();
    expect(await screen.findByLabelText("Old access token")).toHaveValue("");
    expect(screen.queryByRole("alert")).toBeNull();
    expect(window.localStorage.getItem(TOKEN_OF_2X_KEY)).toBeNull();
  });

  it("waits after too many wrong tries, like every other form", async () => {
    window.localStorage.setItem(TOKEN_OF_2X_KEY, "the-old-token");
    serve({ "GET /api/v1/session": UPDATED, [TRADE]: slowedDown(24) });
    await openRefused();
    expect(await screen.findByText(TOO_MANY_TRIES)).toBeVisible();
    expect(
      screen.getByRole("button", { name: "Try again in 24 s" }),
    ).toBeDisabled();
    // It was not wrong, so it stays for the next visit.
    expect(window.localStorage.getItem(TOKEN_OF_2X_KEY)).not.toBeNull();
  });

  it("shows the sign-in page once somebody finished the setup, and forgets the token", async () => {
    window.localStorage.setItem(TOKEN_OF_2X_KEY, "the-old-token");
    serve({ "GET /api/v1/session": SIGNED_OUT });
    await openRefused();
    expect(await screen.findByLabelText("Sign-in name")).toBeVisible();
    expect(window.localStorage.getItem(TOKEN_OF_2X_KEY)).toBeNull();
  });

  it("does the same when that happened a moment ago", async () => {
    window.localStorage.setItem(TOKEN_OF_2X_KEY, "the-old-token");
    serve({
      "GET /api/v1/session": UPDATED,
      [TRADE]: () =>
        json({ code: "old_token_dead", error: "It is over." }, 410),
    });
    await openRefused();
    expect(await screen.findByLabelText("Sign-in name")).toBeVisible();
    expect(window.localStorage.getItem(TOKEN_OF_2X_KEY)).toBeNull();
  });
});

describe("the outside sign-in service (#1047)", () => {
  const WITH_ONE: Answer = () =>
    json({ state: "signed_out", sign_in_service: "Pocket ID" });
  const RETURN = "POST /api/v1/sign-in-service/return";
  const LEAVE = "POST /api/v1/sign-in-service/leave";
  // jsdom goes nowhere but to a fragment.
  const TO_THE_SERVICE: Answer = () => json({ address: "#at-the-service" });
  const signInForm = () => screen.findByRole("heading", { name: "Sign in" });

  /** Come back from the service. Each trip has a state of its own. */
  let trips = 0;
  function comeBack(sent = "code=c1") {
    window.history.replaceState(
      null,
      "",
      `/auth/callback?${sent}&state=s${++trips}`,
    );
    // As the app runs, where React does every effect twice while developing.
    openLink("/auth/callback", "", StrictMode);
    return `s${trips}`;
  }

  afterEach(() => {
    window.sessionStorage.clear();
    window.history.replaceState(null, "", "/");
  });

  it("is offered under the password, and brings the reader back to their page", async () => {
    const { sent } = serve({
      "GET /api/v1/session": WITH_ONE,
      [LEAVE]: TO_THE_SERVICE,
      [RETURN]: SIGNED_IN,
    });
    window.history.replaceState(null, "", "/v/main/n/garden?view=read");
    await openRefused();
    const button = await screen.findByRole("button", {
      name: "Sign in with Pocket ID",
    });
    fireEvent.click(screen.getByRole("checkbox"));
    fireEvent.click(button);
    await waitFor(() => expect(window.location.hash).toBe("#at-the-service"));
    expect(sent).toEqual([
      { to: LEAVE, body: { keep_signed_in: true, another_account: false } },
    ]);
    cleanup();

    const state = comeBack();
    await waitFor(() =>
      expect(screen.getByTestId("address")).toHaveTextContent(
        "/v/main/n/garden",
      ),
    );
    // What the service sent counts once.
    expect(sent.filter(({ to }) => to === RETURN)).toEqual([
      { to: RETURN, body: { code: "c1", state } },
    ]);
  });

  it("is not offered where none is connected", async () => {
    serve({ "GET /api/v1/session": SIGNED_OUT });
    await openRefused();
    await signInForm();
    expect(screen.queryByText("or")).toBeNull();
    expect(screen.queryByRole("button", { name: /Sign in with/ })).toBeNull();
  });

  it("says on the sign-in page why the service let nobody in", async () => {
    mocks.acceptGemma.mockImplementation(() => notifyUnauthorized());
    serve({
      "GET /api/v1/session": WITH_ONE,
      [RETURN]: () =>
        json(
          {
            code: "sign_in_service_refuses_address",
            error: "Pocket ID doesn't accept this address yet.",
          },
          403,
        ),
    });
    comeBack("error=invalid_request");
    // The app starts, and the first thing it asks for is refused.
    fireEvent.click(await screen.findByRole("button", MODEL_BUTTON));
    await signInForm();
    expect(screen.getByRole("alert")).toHaveTextContent(
      "Pocket ID doesn't accept this address yet.",
    );
    expect(screen.getByLabelText("Password")).toBeVisible();
  });

  it("tells a visitor nobody added, and lets them pick another account", async () => {
    const { sent } = serve({
      "GET /api/v1/session": WITH_ONE,
      [LEAVE]: TO_THE_SERVICE,
      [RETURN]: () =>
        json({ state: "stranger", service: "Pocket ID", account: "wim.k" }),
    });
    comeBack();
    const heading = await screen.findByRole("heading", {
      name: "Nobody has added you here yet",
    });
    await waitFor(() => expect(heading).toHaveFocus());
    expect(screen.getByText(/Pocket ID says you are/)).toHaveTextContent(
      "Pocket ID says you are wim.k, and that account belongs to nobody on this Hatchdoor.",
    );
    // A reload would hand over a code that is used up.
    expect(window.location.search).toBe("");
    press("Try another Pocket ID account");
    await waitFor(() => expect(window.location.hash).toBe("#at-the-service"));
    expect(sent.at(-1)?.body).toEqual({
      keep_signed_in: false,
      another_account: true,
    });
    press("Go to sign-in");
    expect(screen.getByTestId("address")).toHaveTextContent(/^\/sign-in$/);
  });

  it.each([
    [["otp"], "signed you in with a one-time code."],
    [["pwd"], "signed you in with a password alone."],
    [[], "didn't say that you used a passkey, or a password and a code."],
  ])("asks for a code of its own after %j", async (words, why) => {
    const { sent } = serve({
      [RETURN]: () =>
        json({
          state: "code_needed",
          service: "Pocket ID",
          sign_in_name: "lotte",
          words,
        }),
      "POST /api/v1/sign-in-service/code": inTurn(WRONG_CODE, SIGNED_IN),
    });
    comeBack();
    expect(
      await screen.findByRole("heading", { name: "One more thing, lotte" }),
    ).toBeVisible();
    expect(screen.getByText(/so Hatchdoor also asks/i)).toHaveTextContent(why);
    type("Six digits", "123456");
    press("Sign in");
    expect(await screen.findByRole("alert")).toHaveTextContent(
      "That code isn't right",
    );
    type("Six digits", "654321");
    press("Sign in");
    expect(await screen.findByRole("button", MODEL_BUTTON)).toBeVisible();
    expect(sent.at(-1)?.body).toEqual({
      authenticator_code: "654321",
      keep_signed_in: false,
    });
  });

  it("sets up an authenticator app for someone who has none", async () => {
    const { sent } = serve({
      [RETURN]: () =>
        json({
          state: "code_needed",
          service: "Pocket ID",
          sign_in_name: "lotte",
          words: ["otp"],
          authenticator: { key: KEY, address: ADDRESS, scan: ["10", "01"] },
        }),
      "POST /api/v1/sign-in-service/code": SIGNED_IN,
    });
    comeBack();
    expect(
      await screen.findByText(/Besides Pocket ID, Hatchdoor asks/),
    ).toBeVisible();
    type("Six digits", "123456");
    press("Sign in");
    await waitFor(() =>
      expect(sent.at(-1)?.body).toEqual({
        authenticator_code: "123456",
        authenticator_key: KEY,
        keep_signed_in: false,
      }),
    );
  });

  it("goes to the reader's own page after connecting an account", async () => {
    window.sessionStorage.setItem(
      "hatchdoor_service_trip",
      JSON.stringify({ to: "/settings?page=you&open=sign-in", purpose: "tie" }),
    );
    serve({ [RETURN]: () => json({ state: "tied", service: "Pocket ID" }) });
    comeBack();
    await waitFor(() =>
      expect(screen.getByTestId("address")).toHaveTextContent("/settings"),
    );
  });

  it.each(["https://elsewhere.example", "//elsewhere.example", "/\\elsewhere"])(
    "never goes on to %s",
    async (to) => {
      window.sessionStorage.setItem(
        "hatchdoor_service_trip",
        JSON.stringify({ to }),
      );
      serve({ [RETURN]: SIGNED_IN });
      comeBack();
      await waitFor(() =>
        expect(screen.getByTestId("address")).toHaveTextContent(/^\/$/),
      );
    },
  );

  it("is an ordinary address without anything from the service", async () => {
    const { sent } = serve({});
    openLink("/auth/callback", "");
    expect(await screen.findByRole("button", MODEL_BUTTON)).toBeVisible();
    expect(sent).toEqual([]);
  });
});

describe("the outside sign-in service on a link, and straight to it (#1048)", () => {
  const RETURN = "POST /api/v1/sign-in-service/return";
  const LEAVE = "POST /api/v1/sign-in-service/leave";
  const TO_THE_SERVICE: Answer = () => json({ address: "#at-the-service" });
  const TAKEN: Answer = () =>
    json(
      {
        code: "account_taken",
        error: "That Pocket ID account already belongs to someone here.",
      },
      409,
    );
  const CHOICE = { name: "How do you want to sign in?" };
  const WITH_POCKET_ID = { name: /^With Pocket ID/ };
  const WITH_A_PASSWORD = { name: /^With a password/ };
  const SETUP: Record<string, Answer> = {
    "POST /api/v1/setup/check": () => new Response(null, { status: 204 }),
    "GET /api/v1/session": () =>
      json({ state: "not_set_up", sign_in_service: "Pocket ID" }),
    "POST /api/v1/setup/leave": TO_THE_SERVICE,
  };
  const INVITE: Record<string, Answer> = {
    "POST /api/v1/invite/check": () =>
      json({
        sign_in_name: "lotte",
        invited_by: "nora",
        sign_in_service: "Pocket ID",
      }),
    "GET /api/v1/session": () =>
      json({ state: "signed_out", sign_in_service: "Pocket ID" }),
    "POST /api/v1/invite/leave": TO_THE_SERVICE,
  };
  const DIRECT: Answer = () =>
    json({
      state: "signed_out",
      sign_in_service: "Pocket ID",
      sign_in_direct: true,
    });
  const atTheService = () =>
    waitFor(() => expect(window.location.hash).toBe("#at-the-service"));

  let trips = 0;
  /** Come back on another page load, with what the tab still knows. */
  function comeBack() {
    cleanup();
    const search = `?code=c1&state=l${++trips}`;
    window.history.replaceState(null, "", `/auth/callback${search}`);
    openLink("/auth/callback", "", StrictMode);
  }
  /** Where the browser is, as the app reads it. */
  const isAt = (address: string) =>
    window.history.replaceState(null, "", address);

  afterEach(() => {
    window.sessionStorage.clear();
    isAt("/");
  });

  it("offers a first admin the service as a step of its own", async () => {
    const { sent } = serve({ ...SETUP, [RETURN]: inTurn(TAKEN, SIGNED_IN) });
    openSetup();
    expect(await screen.findByText("Step 1 of 4")).toBeVisible();
    type("Sign-in name", "lotte");
    press("Next");
    expect(screen.getByRole("heading", CHOICE)).toHaveFocus();
    expect(screen.getByText("Step 2 of 4")).toBeVisible();
    fireEvent.click(screen.getByRole("button", WITH_A_PASSWORD));
    expect(screen.getByText("Step 3 of 4")).toBeVisible();
    press("Back");
    fireEvent.click(screen.getByRole("button", WITH_POCKET_ID));
    await atTheService();
    expect(sent.at(-1)).toEqual({
      to: "POST /api/v1/setup/leave",
      body: { code: "the-code", sign_in_name: "lotte", another_account: false },
    });

    // An account of somebody else: back at the choice, for another one.
    comeBack();
    expect(await screen.findByRole("heading", CHOICE)).toBeVisible();
    expect(screen.getByTestId("address")).toHaveTextContent("/setup#the-code");
    expect(screen.getByRole("alert")).toHaveTextContent(
      "already belongs to someone here",
    );
    isAt("/");
    fireEvent.click(screen.getByRole("button", WITH_POCKET_ID));
    await atTheService();
    expect(sent.at(-1)?.body).toEqual({
      code: "the-code",
      sign_in_name: "lotte",
      another_account: true,
    });

    // Loaded again, the name is still there, until the reader goes back to it.
    cleanup();
    openSetup();
    expect(await screen.findByRole("heading", CHOICE)).toBeVisible();
    press("Back");
    expect(screen.getByLabelText("Sign-in name")).toHaveValue("lotte");
    cleanup();
    openSetup();
    expect(await screen.findByLabelText("Sign-in name")).toHaveValue("");

    comeBack();
    expect(await screen.findByRole("button", MODEL_BUTTON)).toBeVisible();
    expect(screen.getByTestId("address")).toHaveTextContent(/^\/$/);
  });

  it("asks an invited person for a code when the sign-in there is weak, and not about staying signed in", async () => {
    const { sent } = serve({
      ...INVITE,
      [RETURN]: () =>
        json({
          state: "code_needed",
          service: "Pocket ID",
          sign_in_name: "lotte",
          words: ["otp"],
          authenticator: { key: KEY, address: ADDRESS, scan: ["10", "01"] },
        }),
      "POST /api/v1/sign-in-service/code": SIGNED_IN,
    });
    openLink("/invite");
    expect(
      await screen.findByRole("heading", { name: "Welcome, lotte" }),
    ).toBeVisible();
    expect(screen.getByRole("heading", CHOICE)).toBeVisible();
    expect(screen.getByText("Step 1 of 3")).toBeVisible();
    expect(screen.getByText(/added you to this Hatchdoor/)).toHaveTextContent(
      "Choose how you want to sign in, and you're in.",
    );
    fireEvent.click(screen.getByRole("button", WITH_POCKET_ID));
    await atTheService();
    comeBack();
    expect(
      await screen.findByRole("heading", {
        name: "Add a code from your phone",
      }),
    ).toBeVisible();
    expect(screen.queryByRole("checkbox")).toBeNull();
    expect(screen.getByText("Step 2 of 2")).toBeVisible();
    // Loaded again, and by hand: the link goes on.
    press("Back");
    expect(await screen.findByRole("heading", CHOICE)).toBeVisible();
    isAt("/auth/callback");
    cleanup();
    openLink("/auth/callback", "");
    expect(await screen.findByRole("heading", CHOICE)).toBeVisible();
    comeBack();
    await screen.findByRole("heading", { name: "Add a code from your phone" });
    type("Six digits", "123456");
    press("Start using Hatchdoor");
    expect(await screen.findByRole("button", MODEL_BUTTON)).toBeVisible();
    expect(sent.at(-1)?.body).toMatchObject({ keep_signed_in: false });
  });

  it("still takes a password from an invited person, longer without a code", async () => {
    serve({
      ...INVITE,
      "POST /api/v1/invite/check": () =>
        json({
          sign_in_name: "lotte",
          invited_by: "nora",
          sign_in_service: "Pocket ID",
          code_optional: true,
        }),
    });
    openLink("/invite");
    expect(await screen.findByText("Step 1 of 2")).toBeVisible();
    fireEvent.click(screen.getByRole("button", WITH_A_PASSWORD));
    expect(screen.getByText("Step 2 of 2")).toBeVisible();
    expect(
      screen.getByText(/An admin decided you don't need a code/),
    ).toBeVisible();
  });

  it("goes straight to the service, with no form on the way", async () => {
    const { sent } = serve({
      "GET /api/v1/session": DIRECT,
      [LEAVE]: TO_THE_SERVICE,
    });
    await openRefused();
    await atTheService();
    // This page itself, done loading.
    fireEvent(window, new PageTransitionEvent("pageshow"));
    await act(async () => {});
    expect(screen.queryByLabelText("Password")).toBeNull();
    expect(sent.map(({ to }) => to)).toEqual([LEAVE]);
  });

  it("stays, and says why, when the service can't be reached", async () => {
    const AWAY: Answer = () =>
      json(
        {
          code: "sign_in_service_down",
          error: "Hatchdoor can't reach Pocket ID.",
        },
        502,
      );
    const { sent } = serve({ "GET /api/v1/session": DIRECT, [LEAVE]: AWAY });
    await openRefused();
    // The server would not send them: the page says why.
    expect(
      await screen.findByRole("heading", { name: "Sign in" }),
    ).toBeVisible();
    expect(screen.getByRole("alert")).toHaveTextContent("can't reach");
    expect(sent).toEqual([
      { to: LEAVE, body: { keep_signed_in: false, another_account: false } },
    ]);
  });

  it("lands on a page that says so after signing out", async () => {
    const { sent } = serve({
      "GET /api/v1/session": DIRECT,
      "POST /api/v1/sign-out": () => new Response(null, { status: 204 }),
      [LEAVE]: TO_THE_SERVICE,
      "POST /api/v1/sign-in": SIGNED_IN,
    });
    await signOut();
    await openRefused();
    const heading = await screen.findByRole("heading", {
      name: "You are signed out",
    });
    await waitFor(() => expect(heading).toHaveFocus());
    expect(sent.some(({ to }) => to === LEAVE)).toBe(false);
    press("Sign in with Pocket ID");
    await atTheService();
    // Back again from there.
    fireEvent(window, new PageTransitionEvent("pageshow", { persisted: true }));
    await waitFor(() =>
      expect(
        screen.getByRole("button", { name: "Use a password" }),
      ).toBeEnabled(),
    );
    press("Use a password");
    expect(await screen.findByLabelText("Password")).toBeVisible();

    // Whoever signs in next is not told again.
    type("Sign-in name", "lotte");
    type("Password", "three brown foxes");
    press("Sign in");
    await waitFor(() => expect(signedOutHere()).toBe(false));
  });

  it("stays signed out in a browser with no room to remember it", async () => {
    vi.spyOn(Storage.prototype, "setItem").mockImplementation(() => {
      throw new DOMException("full", "QuotaExceededError");
    });
    const { sent } = serve({
      "GET /api/v1/session": DIRECT,
      "POST /api/v1/sign-out": () => new Response(null, { status: 204 }),
      "POST /api/v1/sign-in": SIGNED_IN,
    });
    await signOut();
    await openRefused();
    expect(
      await screen.findByRole("heading", { name: "You are signed out" }),
    ).toBeVisible();
    expect(sent.some(({ to }) => to === LEAVE)).toBe(false);
    press("Use a password");
    await screen.findByLabelText("Password");
    type("Sign-in name", "lotte");
    type("Password", "three brown foxes");
    press("Sign in");
    await waitFor(() => expect(signedOutHere()).toBe(false));
  });

  it("has the password box at an address of its own", async () => {
    const { sent } = serve({
      "GET /api/v1/session": DIRECT,
      "POST /api/v1/sign-in": SIGNED_IN,
    });
    openLink("/sign-in", "");
    expect(await screen.findByLabelText("Password")).toBeVisible();
    expect(sent).toEqual([]);
    type("Sign-in name", "lotte");
    type("Password", "three brown foxes");
    press("Sign in");
    expect(await screen.findByRole("button", MODEL_BUTTON)).toBeVisible();
    expect(screen.getByTestId("address")).toHaveTextContent(/^\/$/);
  });

  it.each([
    [
      "what a proof came to",
      () => json({ state: "proved", service: "Pocket ID" }),
      /^Pocket ID confirmed that it's you/,
    ],
    ["why a proof was none", TAKEN, /already belongs to someone here/],
  ])("keeps %s for the page it was asked on", async (_, answer, news) => {
    window.sessionStorage.setItem(
      "hatchdoor_service_trip",
      JSON.stringify({ to: "/stats", purpose: "proof" }),
    );
    serve({ [RETURN]: answer });
    comeBack();
    await waitFor(() =>
      expect(screen.getByTestId("address")).toHaveTextContent("/stats"),
    );
    expect(lastProofNews()).toMatch(news);
    noteProofNews(null);
  });

  it("shows the app at that address on a demo", async () => {
    serve({ "GET /api/v1/session": () => new Response(null, { status: 404 }) });
    openLink("/sign-in", "");
    expect(await screen.findByRole("button", MODEL_BUTTON)).toBeVisible();
  });

  it("does not go straight away from an edit that waits", async () => {
    const { sent } = serve({
      "GET /api/v1/session": inTurn(SIGNED_IN, DIRECT),
    });
    await readSession();
    holdAppReload("note:one", true, {
      note: "Garden plans",
      savesItself: true,
      person: "lotte",
    });
    await openRefused();
    expect(
      await screen.findByRole("heading", { name: "Sign in again" }),
    ).toBeVisible();
    expect(sent).toEqual([]);
  });
});

describe("an invite link (#1037)", () => {
  const LIVE: Answer = () =>
    json({ sign_in_name: "lotte", invited_by: "nora" });
  const DEAD: Answer = () =>
    json({ code: "invite_link_dead", error: "This link is dead." }, 410);
  const openInvite = (code?: string) => openLink("/invite", code);
  const WELCOME = { name: "Welcome, lotte" };

  it("says who it is from, takes a password and a code, and opens the app", async () => {
    const { sent } = serve({
      "POST /api/v1/invite/check": LIVE,
      "GET /api/v1/session": SIGNED_OUT,
      "POST /api/v1/invite": inTurn(PHONE_NEEDED, SIGNED_IN),
    });
    openInvite();

    expect(await screen.findByRole("heading", WELCOME)).toBeVisible();
    expect(screen.getByText("Step 1 of 2")).toBeVisible();
    expect(screen.getByText(/added you to this Hatchdoor/)).toHaveTextContent(
      "nora added you to this Hatchdoor. Choose a password, and you're in.",
    );
    expect(screen.queryByLabelText("Sign-in name")).toBeNull();
    type("Password", "three brown foxes");
    press("Next");

    expect(await screen.findByText("Step 2 of 2")).toBeVisible();
    type("Six digits", "123456");
    fireEvent.click(screen.getByRole("checkbox"));
    press("Start using Hatchdoor");

    expect(await screen.findByRole("button", MODEL_BUTTON)).toBeVisible();
    expect(screen.getByTestId("address")).toHaveTextContent(/^\/$/);
    const chosen = {
      code: "the-code",
      sign_in_name: "lotte",
      password: "three brown foxes",
    };
    expect(sent.map((each) => each.body)).toEqual([
      { code: "the-code" },
      { ...chosen, keep_signed_in: false },
      {
        ...chosen,
        keep_signed_in: true,
        authenticator_key: KEY,
        authenticator_code: "123456",
      },
    ]);
  });

  it("lets somebody excused from a code join with a longer password, or choose one after all", async () => {
    const { sent } = serve({
      "POST /api/v1/invite/check": () =>
        json({
          sign_in_name: "lotte",
          invited_by: "nora",
          code_optional: true,
        }),
      "GET /api/v1/session": SIGNED_OUT,
      "POST /api/v1/invite": inTurn(PHONE_NEEDED, SIGNED_IN),
    });
    openInvite();
    expect(await screen.findByRole("heading", WELCOME)).toBeVisible();
    expect(screen.queryByText("Step 1 of 2")).toBeNull();
    type("Password", "fourteen chars");
    press("Start using Hatchdoor");
    expect(screen.getByRole("alert")).toHaveTextContent(
      "Use at least 15 characters.",
    );
    expect(sent).toHaveLength(1);

    fireEvent.click(
      screen.getByRole("checkbox", { name: /Use a code from my phone/ }),
    );
    expect(screen.getByText("Step 1 of 2")).toBeVisible();
    press("Next");
    expect(await screen.findByText("Step 2 of 2")).toBeVisible();
    expect(sent.at(-1)?.body).toMatchObject({
      password: "fourteen chars",
      with_a_code: true,
    });
  });

  it("asks for a code when they are excused after the page opened", async () => {
    const { sent } = serve({
      "POST /api/v1/invite/check": () =>
        json({
          sign_in_name: "lotte",
          invited_by: "nora",
          code_optional: false,
        }),
      "GET /api/v1/session": SIGNED_OUT,
      "POST /api/v1/invite": PHONE_NEEDED,
    });
    openInvite();
    await screen.findByRole("heading", WELCOME);
    type("Password", "fifteen chars!!");
    press("Next");
    expect(await screen.findByText("Step 2 of 2")).toBeVisible();
    expect(sent.at(-1)?.body).toMatchObject({ with_a_code: true });
  });

  it("ends with the password for somebody excused from a code", async () => {
    const { sent } = serve({
      "POST /api/v1/invite/check": () =>
        json({
          sign_in_name: "lotte",
          invited_by: "nora",
          code_optional: true,
        }),
      "GET /api/v1/session": SIGNED_OUT,
      "POST /api/v1/invite": SIGNED_IN,
    });
    openInvite();
    await screen.findByRole("heading", WELCOME);
    type("Password", "fifteen chars!!");
    press("Start using Hatchdoor");
    expect(await screen.findByRole("button", MODEL_BUTTON)).toBeVisible();
    expect(sent.at(-1)?.body).toEqual({
      code: "the-code",
      sign_in_name: "lotte",
      password: "fifteen chars!!",
      keep_signed_in: false,
      with_a_code: false,
    });
  });

  it("says so when an admin renames them while the page is open", async () => {
    let name = "lotte";
    const { sent } = serve({
      "POST /api/v1/invite/check": () =>
        json({ sign_in_name: name, invited_by: "nora" }),
      "GET /api/v1/session": SIGNED_OUT,
      "POST /api/v1/invite": inTurn(
        () =>
          json(
            {
              code: "sign_in_name_changed",
              error: "An admin changed your sign-in name to charlotte.",
              field: "sign_in_name",
            },
            409,
          ),
        PHONE_NEEDED,
      ),
    });
    openInvite();
    await screen.findByRole("heading", WELCOME);
    type("Password", "three brown foxes");
    name = "charlotte";
    press("Next");
    expect(
      await screen.findByRole("heading", { name: "Welcome, charlotte" }),
    ).toBeVisible();
    expect(screen.getByRole("alert")).toHaveTextContent(
      "An admin changed your sign-in name to charlotte.",
    );
    expect(screen.getByLabelText("Password")).toHaveValue("three brown foxes");
    press("Next");
    expect(await screen.findByText("Step 2 of 2")).toBeVisible();
    expect(sent.at(-1)?.body).toMatchObject({ sign_in_name: "charlotte" });
  });

  it("does not take a session it cannot read for nobody signed in", async () => {
    let session: Answer = () => json({}, 502);
    serve({
      "POST /api/v1/invite/check": LIVE,
      "GET /api/v1/session": () => session(),
    });
    openInvite();
    expect(
      await screen.findByText(/Could not reach the Hatchdoor server/),
    ).toBeVisible();
    session = NORA_SIGNED_IN;
    press("Try again");
    expect(
      await screen.findByRole("heading", { name: "This invite is for lotte" }),
    ).toBeVisible();
  });

  it("signs somebody else out only when they say so, and then loads again", async () => {
    window.localStorage.setItem(SIGNED_IN_ID_KEY, "id-nora");
    resetAppPerson();
    let session = NORA_SIGNED_IN;
    const { sent } = serve({
      "POST /api/v1/invite/check": LIVE,
      "GET /api/v1/session": () => session(),
      "POST /api/v1/sign-out": () => {
        session = SIGNED_OUT;
        return new Response(null, { status: 204 });
      },
      "POST /api/v1/invite": inTurn(PHONE_NEEDED, SIGNED_IN),
    });
    openInvite();

    expect(
      await screen.findByRole("heading", { name: "This invite is for lotte" }),
    ).toBeVisible();
    expect(screen.getByText(/You are signed in as/)).toHaveTextContent(
      "You are signed in as nora in this browser.",
    );
    expect(sent.map((each) => each.to)).toEqual(["POST /api/v1/invite/check"]);

    press("Sign nora out and go on as lotte");
    expect(await screen.findByRole("heading", WELCOME)).toBeVisible();
    type("Password", "three brown foxes");
    press("Next");
    await screen.findByLabelText("Six digits");
    type("Six digits", "123456");
    press("Start using Hatchdoor");
    await waitFor(() => expect(mocks.reloadByItself).toHaveBeenCalledOnce());
  });

  it("lets somebody else go back to their notes, still signed in", async () => {
    const { sent } = serve({
      "POST /api/v1/invite/check": LIVE,
      "GET /api/v1/session": NORA_SIGNED_IN,
    });
    openInvite();
    fireEvent.click(
      await screen.findByRole("button", { name: "Back to my notes" }),
    );
    expect(await screen.findByRole("button", MODEL_BUTTON)).toBeVisible();
    expect(sent.map((each) => each.to)).toEqual(["POST /api/v1/invite/check"]);
  });

  it.each([
    ["before it is used", DEAD, LIVE],
    ["while it is used", LIVE, DEAD],
  ])("says a link no longer works %s", async (_, check, join) => {
    serve({
      "POST /api/v1/invite/check": check,
      "GET /api/v1/session": SIGNED_OUT,
      "POST /api/v1/invite": join,
    });
    openInvite();
    if (check === LIVE) {
      await screen.findByRole("heading", WELCOME);
      type("Password", "three brown foxes");
      press("Next");
    }
    expect(
      await screen.findByRole("heading", {
        name: "This invite no longer works",
      }),
    ).toBeVisible();
    press("Go to sign-in");
    expect(await screen.findByRole("button", MODEL_BUTTON)).toBeVisible();
  });
});

describe("a reset link (#1038)", () => {
  const about = (authenticator_code_needed: boolean): Answer => {
    return () => json({ sign_in_name: "lotte", authenticator_code_needed });
  };
  const DEAD: Answer = () =>
    json({ code: "reset_link_dead", error: "This link is dead." }, 410);
  const PROVED: Answer = () => json({ proof: "the-proof" });
  const PROOF_NEEDED: Answer = () =>
    json({ code: "reset_proof_needed", error: "Prove it first." }, 403);
  const openReset = (code?: string) => openLink("/reset", code);
  const TITLE = { name: "Get back in, lotte" };
  const PASSWORD = "three brown foxes";

  it("asks for the code from the phone, then a new password, and opens the app", async () => {
    const { sent } = serve({
      "POST /api/v1/reset/check": about(true),
      // Their own sign-in here is nobody else's.
      "GET /api/v1/session": SIGNED_IN,
      "POST /api/v1/reset/prove": inTurn(WRONG_CODE, PROVED),
      "POST /api/v1/reset": SIGNED_IN,
    });
    openReset();
    expect(await screen.findByRole("heading", TITLE)).toBeVisible();
    expect(screen.getByText("Step 1 of 2")).toBeVisible();
    expect(screen.queryByLabelText("New password")).toBeNull();
    type("Six digits", "12345");
    press("Next");
    expect(sent).toHaveLength(1);
    // The sixth one sends it.
    type("Six digits", "123456");
    expect(await screen.findByText(/That code isn't right/)).toBeVisible();
    expect(screen.getByLabelText("Six digits")).toHaveValue("");
    type("Six digits", "654321");

    expect(await screen.findByText("Step 2 of 2")).toBeVisible();
    expect(screen.queryByRole("alert")).toBeNull();
    expect(
      screen.getByText("Your other devices get signed out."),
    ).toBeVisible();
    type("New password", PASSWORD);
    fireEvent.click(screen.getByRole("checkbox"));
    press("Save and sign in");
    expect(await screen.findByRole("button", MODEL_BUTTON)).toBeVisible();
    expect(screen.getByTestId("address")).toHaveTextContent(/^\/$/);
    expect(sent.map(({ to, body }) => [to, body])).toEqual([
      ["POST /api/v1/reset/check", { code: "the-code" }],
      [
        "POST /api/v1/reset/prove",
        { code: "the-code", authenticator_code: "123456" },
      ],
      [
        "POST /api/v1/reset/prove",
        { code: "the-code", authenticator_code: "654321" },
      ],
      [
        "POST /api/v1/reset",
        {
          code: "the-code",
          proof: "the-proof",
          sign_in_name: "lotte",
          password: PASSWORD,
          keep_signed_in: true,
        },
      ],
    ]);
  });

  it("asks for the code again once it no longer counts, and keeps the password", async () => {
    serve({
      "POST /api/v1/reset/check": about(true),
      "GET /api/v1/session": SIGNED_OUT,
      "POST /api/v1/reset/prove": PROVED,
      "POST /api/v1/reset": inTurn(PROOF_NEEDED, SIGNED_IN),
    });
    openReset();
    await screen.findByRole("heading", TITLE);
    type("Six digits", "123456");
    await screen.findByText("Step 2 of 2");
    type("New password", PASSWORD);
    press("Save and sign in");
    expect(await screen.findByRole("alert")).toHaveTextContent(
      "Your code no longer counts. Type the one your phone shows now.",
    );
    type("Six digits", "123456");
    await screen.findByText("Step 2 of 2");
    expect(screen.queryByRole("alert")).toBeNull();
    expect(screen.getByLabelText("New password")).toHaveValue(PASSWORD);
    press("Save and sign in");
    expect(await screen.findByRole("button", MODEL_BUTTON)).toBeVisible();
  });

  it("has someone without a code add their phone after the password", async () => {
    const { sent } = serve({
      "POST /api/v1/reset/check": about(false),
      "GET /api/v1/session": SIGNED_OUT,
      "POST /api/v1/reset": inTurn(PHONE_NEEDED, SIGNED_IN),
    });
    openReset();
    expect(await screen.findByRole("heading", TITLE)).toBeVisible();
    expect(
      screen.getByText(/choose a new password and add your phone again/),
    ).toBeVisible();
    type("New password", PASSWORD);
    press("Next");
    expect(
      await screen.findByRole("heading", {
        name: "Add a code from your phone",
      }),
    ).toBeVisible();
    type("Six digits", "123456");
    press("Save and sign in");
    expect(await screen.findByRole("button", MODEL_BUTTON)).toBeVisible();
    expect(sent.at(-1)?.body).toMatchObject({
      authenticator_key: KEY,
      authenticator_code: "123456",
    });
  });

  it("asks for the code of a phone they added meanwhile", async () => {
    serve({
      "POST /api/v1/reset/check": inTurn(about(false), about(true)),
      "GET /api/v1/session": SIGNED_OUT,
      "POST /api/v1/reset": PROOF_NEEDED,
    });
    openReset();
    await screen.findByRole("heading", TITLE);
    type("New password", PASSWORD);
    press("Next");
    expect(await screen.findByRole("alert")).toHaveTextContent(
      "You added a phone since you opened this link. Type the code it shows now.",
    );
    expect(screen.getByLabelText("Six digits")).toBeVisible();
  });

  it("goes on under a new name for someone who is signed in here", async () => {
    const renamed: Answer = () =>
      json({ sign_in_name: "charlotte", authenticator_code_needed: true });
    serve({
      "POST /api/v1/reset/check": inTurn(about(true), renamed),
      "GET /api/v1/session": SIGNED_IN,
      "POST /api/v1/reset/prove": PROVED,
      "POST /api/v1/reset": () =>
        json(
          { code: "sign_in_name_changed", error: "You are charlotte now." },
          409,
        ),
    });
    openReset();
    await screen.findByRole("heading", TITLE);
    type("Six digits", "123456");
    await screen.findByText("Step 2 of 2");
    type("New password", PASSWORD);
    press("Save and sign in");
    expect(await screen.findByRole("alert")).toHaveTextContent(
      "You are charlotte now.",
    );
    expect(screen.getByLabelText("New password")).toHaveValue(PASSWORD);
  });

  it("opens the app when the reset went through but its answer was lost", async () => {
    serve({
      "POST /api/v1/reset/check": about(true),
      "GET /api/v1/session": SIGNED_OUT,
      "POST /api/v1/reset/prove": inTurn(PROVED, DEAD),
      "POST /api/v1/reset": () => new Response("", { status: 502 }),
    });
    openReset();
    await screen.findByRole("heading", TITLE);
    type("Six digits", "123456");
    await screen.findByText("Step 2 of 2");
    type("New password", PASSWORD);
    press("Save and sign in");
    await screen.findByRole("alert");
    press("Back");
    type("Six digits", "654321");
    // The app starts, and asks for a sign-in when it has none.
    expect(await screen.findByRole("button", MODEL_BUTTON)).toBeVisible();
    expect(screen.queryByText(/no longer works/)).toBeNull();
  });

  it("starts at the password when an admin removes the code meanwhile", async () => {
    serve({
      "POST /api/v1/reset/check": inTurn(about(true), about(false)),
      "GET /api/v1/session": SIGNED_OUT,
      "POST /api/v1/reset/prove": PHONE_NEEDED,
    });
    openReset();
    await screen.findByRole("heading", TITLE);
    type("Six digits", "123456");
    expect(await screen.findByLabelText("New password")).toBeVisible();
  });

  it("asks who is there when somebody else is signed in", async () => {
    serve({
      "POST /api/v1/reset/check": about(true),
      "GET /api/v1/session": NORA_SIGNED_IN,
    });
    openReset();
    expect(
      await screen.findByRole("heading", {
        name: "This reset link is for lotte",
      }),
    ).toBeVisible();
  });

  it.each(["when it is opened", "at the code", "at the password"])(
    "says a link no longer works %s",
    async (when) => {
      serve({
        "POST /api/v1/reset/check":
          when === "when it is opened" ? DEAD : about(true),
        "GET /api/v1/session": SIGNED_OUT,
        "POST /api/v1/reset/prove": when === "at the code" ? DEAD : PROVED,
        "POST /api/v1/reset": DEAD,
      });
      openReset();
      if (when !== "when it is opened") {
        await screen.findByRole("heading", TITLE);
        type("Six digits", "123456");
      }
      if (when === "at the password") {
        await screen.findByText("Step 2 of 2");
        type("New password", PASSWORD);
        press("Save and sign in");
      }
      expect(
        await screen.findByRole("heading", {
          name: "This reset link no longer works",
        }),
      ).toBeVisible();
      press("Go to sign-in");
      expect(await screen.findByRole("button", MODEL_BUTTON)).toBeVisible();
    },
  );
});

describe("too many wrong tries (#1045)", () => {
  afterEach(() => {
    vi.useRealTimers();
  });
  const stopTheClock = () => vi.useFakeTimers({ shouldAdvanceTime: true });
  const pass = (seconds: number) => {
    runEffects();
    return act(() => vi.advanceTimersByTimeAsync(seconds * 1000));
  };

  it("counts down on the button, and lets the same password go after", async () => {
    stopTheClock();
    const { sent } = serve({
      "GET /api/v1/session": SIGNED_OUT,
      "POST /api/v1/sign-in": inTurn(slowedDown(24), SIGNED_IN),
    });
    await openRefused();
    await screen.findByLabelText("Sign-in name");
    type("Sign-in name", "lotte");
    type("Password", "three brown foxes");
    press("Sign in");

    const button = await screen.findByRole("button", {
      name: "Try again in 24 s",
    });
    expect(button).toBeDisabled();
    expect(screen.getByText(TOO_MANY_TRIES)).toBeVisible();
    expect(screen.queryByRole("alert")).toBeNull();
    fireEvent.submit(button.closest("form")!);
    expect(sent).toHaveLength(1);

    await pass(14);
    expect(screen.getByRole("button", { name: /^Try again in/ })).toBeVisible();
    await pass(11);
    expect(screen.queryByText(TOO_MANY_TRIES)).toBeNull();
    expect(screen.getByLabelText("Password")).toHaveValue("three brown foxes");
    press("Sign in");
    expect(await screen.findByRole("button", MODEL_BUTTON)).toBeVisible();
  });

  it("does not send a code by itself while it waits", async () => {
    stopTheClock();
    const { sent } = serve({
      "GET /api/v1/session": SIGNED_OUT,
      "POST /api/v1/sign-in": inTurn(CODE_NEEDED, slowedDown(30), SIGNED_IN),
    });
    await openRefused();
    await screen.findByLabelText("Sign-in name");
    type("Sign-in name", "lotte");
    type("Password", "three brown foxes");
    press("Sign in");
    await screen.findByLabelText("Six digits");
    type("Six digits", "123456");
    expect(await screen.findByText(TOO_MANY_TRIES)).toBeVisible();
    // The code will have changed by then.
    expect(screen.getByLabelText("Six digits")).toHaveValue("");
    type("Six digits", "654321");
    expect(sent).toHaveLength(2);
    await pass(31);
    press("Sign in");
    expect(await screen.findByRole("button", MODEL_BUTTON)).toBeVisible();
  });

  it("holds back the pages of a one-time link too", async () => {
    stopTheClock();
    serve({
      "POST /api/v1/reset/check": () =>
        json({ sign_in_name: "lotte", authenticator_code_needed: true }),
      "GET /api/v1/session": SIGNED_OUT,
      "POST /api/v1/reset/prove": inTurn(slowedDown(5), () =>
        json({ proof: "the-proof" }),
      ),
      "POST /api/v1/reset": slowedDown(7),
    });
    openLink("/reset");
    await screen.findByLabelText("Six digits");
    type("Six digits", "123456");
    expect(
      await screen.findByRole("button", { name: "Try again in 5 s" }),
    ).toBeDisabled();
    await pass(6);
    type("Six digits", "123456");
    expect(await screen.findByText("Step 2 of 2")).toBeVisible();
    type("New password", "three brown foxes");
    press("Save and sign in");
    expect(
      await screen.findByRole("button", { name: "Try again in 7 s" }),
    ).toBeDisabled();
    expect(screen.getByText(TOO_MANY_TRIES)).toBeVisible();
  });

  it("calls a link dead that was refused for it: one that works never waits", async () => {
    serve({ "POST /api/v1/reset/check": slowedDown(30) });
    openLink("/reset");
    expect(
      await screen.findByText("This reset link no longer works"),
    ).toBeVisible();
  });
});

describe("plain HTTP from outside the home network (#1045)", () => {
  const httpsNeeded = (mark: string) => () =>
    new Response(JSON.stringify({ code: "https_needed", error: "HTTPS." }), {
      status: 403,
      headers: { "X-Hatchdoor-Https": mark },
    });
  const HTTPS_NEEDED: Answer = httpsNeeded("required");
  const TITLE = { name: "Hatchdoor won't sign you in here" };

  it("says why there is nothing to sign in to, and opens the manual", async () => {
    const { fetchMock } = serve({ "GET /api/v1/session": HTTPS_NEEDED });
    openApp();
    expect(await screen.findByRole("heading", TITLE)).toBeVisible();
    expect(screen.getByText("https://")).toBeVisible();
    expect(screen.queryByRole("textbox")).toBeNull();
    expect(screen.queryByRole("button", MODEL_BUTTON)).toBeNull();
    press("How to add HTTPS");
    await waitFor(() =>
      expect(fetchMock.mock.calls.at(-1)?.[0]).toBe(
        "/docs/guides/how-to-put-hatchdoor-on-the-internet.md",
      ),
    );
  });

  it("does not tell somebody at home that they are outside", async () => {
    serve({ "GET /api/v1/session": httpsNeeded("required-everywhere") });
    openApp();
    expect(await screen.findByRole("heading", TITLE)).toBeVisible();
    expect(screen.getByText(/encrypted connections only/)).toBeVisible();
    expect(screen.queryByText(/outside|keeps working/)).toBeNull();
  });

  it.each(["/setup", "/invite", "/reset"])(
    "says so at %s too",
    async (page) => {
      serve({ [`POST /api/v1${page}/check`]: HTTPS_NEEDED });
      openLink(page);
      expect(await screen.findByRole("heading", TITLE)).toBeVisible();
    },
  );
});
