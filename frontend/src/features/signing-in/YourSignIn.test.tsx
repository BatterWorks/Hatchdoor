import {
  cleanup,
  fireEvent,
  render,
  renderHook,
  screen,
  waitFor,
  within,
} from "@testing-library/react";
import {
  Link,
  MemoryRouter,
  Route,
  Routes,
  useLocation,
} from "react-router-dom";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { onUnauthorized } from "../../api/api";
import { noteVisiting } from "../../lib/visiting";
import {
  CHROME,
  fakeOwnPage,
  HERE,
  RIGHT_CODE,
  RIGHT_PASSWORD,
  stopTheClock,
  TOO_MANY_TRIES,
} from "../../test/ownPageServer";
import type { OwnPage } from "./ownPage";
import { noted, noteTripFailure, tripFailure } from "./serviceTrip";
import { lastSignedInAs, readSession } from "./signInApi";
import { useNoteUnsavedSettings } from "../settings/unsavedSettings";
import { YourSignIn } from "./YourSignIn";

beforeEach(() => {
  stopTheClock();
});

afterEach(() => {
  cleanup();
  vi.useRealTimers();
  onUnauthorized(null);
  vi.restoreAllMocks();
  window.sessionStorage.clear();
  window.location.hash = "";
});

function Address() {
  const { search } = useLocation();
  return <p data-testid="address">{search}</p>;
}

const show = (address = "?page=you") =>
  render(
    <MemoryRouter initialEntries={[`/settings${address}`]}>
      <YourSignIn />
      <Address />
    </MemoryRouter>,
  );
const press = (name: string | RegExp) =>
  fireEvent.click(screen.getByRole("button", { name }));
const type = (label: string, value: string) =>
  fireEvent.change(screen.getByLabelText(label), { target: { value } });
const CODE = "The code from your phone";

it("says who is signed in, and hands over to the sign-in page after signing out", async () => {
  const refused = vi.fn();
  onUnauthorized(refused);
  fakeOwnPage();
  show();
  expect(await screen.findByText("lotte")).toBeVisible();
  expect(screen.getByText(/You are signed in as/)).toHaveTextContent(
    "You are signed in as lotte, an admin.",
  );

  press("Sign out");

  await waitFor(() => expect(refused).toHaveBeenCalledWith("hatchdoor"));
  expect(
    vi
      .mocked(globalThis.fetch)
      .mock.calls.map(([url]) => String(url))
      .filter((url) => url !== "/api/v1/me"),
  ).toEqual(["/api/v1/sign-out"]);
  // The next person at this browser is not greeted by the name.
  expect(lastSignedInAs()).toBeNull();
  expect(window.localStorage.getItem("hatchdoor.signedInAs")).toBeNull();
});

it("stays, and says so, when the server could not be reached", async () => {
  const refused = vi.fn();
  onUnauthorized(refused);
  vi.spyOn(globalThis, "fetch").mockRejectedValue(
    new TypeError("Failed to fetch"),
  );
  show();
  expect(await screen.findByRole("alert")).toHaveTextContent(
    "Could not read how you sign in.",
  );

  // The way out stays, whatever else cannot be read.
  press("Sign out");

  expect(
    await screen.findByText(/Could not reach the Hatchdoor server/),
  ).toBeVisible();
  expect(refused).not.toHaveBeenCalled();

  fakeOwnPage();
  press("Try again");
  expect(await screen.findByText("lotte")).toBeVisible();
});

describe("the lines that open a page", () => {
  it("sum up what is behind them, and open it at an address of its own", async () => {
    fakeOwnPage();
    show();
    expect(
      await screen.findByRole("button", { name: /How you sign in/ }),
    ).toHaveTextContent("A password and a code from your phone");
    press(/Where you are signed in.*2 devices, this one included/);

    expect(screen.getByTestId("address")).toHaveTextContent(
      "?page=you&open=devices",
    );
    expect(
      screen.getByRole("heading", { name: "Where you are signed in" }),
    ).toHaveFocus();
    press(/Your sign-in/);
    expect(screen.getByTestId("address")).toHaveTextContent("?page=you");
  });

  it("say when this is the only device", async () => {
    fakeOwnPage({ sign_ins: [HERE], admin: false });
    show();
    expect(
      await screen.findByRole("button", { name: /Where you are signed in/ }),
    ).toHaveTextContent("Only on this device");
    expect(screen.getByText(/You are signed in as/)).toHaveTextContent(
      "You are signed in as lotte.",
    );
    press(/Where you are signed in/);
    expect(screen.getByText("You are signed in nowhere else.")).toBeVisible();
    expect(
      screen.queryByRole("button", { name: "Sign out everywhere else" }),
    ).toBeNull();
  });
});

describe("for a visitor to a public demo (#1052)", () => {
  beforeEach(() => noteVisiting(true));
  afterEach(() => noteVisiting(false));
  const without = { address: undefined, hidden_in_a_demo: ["address"] };

  it("marks no device as theirs, and hides where each one is", async () => {
    fakeOwnPage({
      sign_ins: [{ ...HERE, ...without, this_device: false }],
    });
    const { unmount } = show();
    expect(await screen.findByText("1 device")).toBeVisible();
    unmount();
    show("?page=you&open=devices");
    const line = (await screen.findByText("Firefox on Linux")).closest(
      ".settings-line",
    );
    expect(line).toHaveTextContent(/· hidden in a demo, at home/);
    expect(line).not.toHaveTextContent("this device");
    expect(
      within(line as HTMLElement).getByRole("button", { name: /Sign out/ }),
    ).toBeVisible();
    expect(screen.queryByText("You are signed in nowhere else.")).toBeNull();
  });

  it("takes no password, and asks for none", async () => {
    fakeOwnPage({ authenticator: null, code_needed: false });
    show("?page=you&open=password");
    for (const label of ["Current password", "New password"]) {
      expect(await screen.findByLabelText(label)).toBeDisabled();
    }
  });
});

describe("where you are signed in", () => {
  it("tells of each device what it is, where, since when and when last used", async () => {
    fakeOwnPage();
    show("?page=you&open=devices");
    const line = (await screen.findByText("Chrome on Windows")).closest(
      ".settings-line",
    );
    expect(line).toHaveTextContent(
      /Last used 28 December · 203\.0\.113\.40, from outside/,
    );
    expect(line).toHaveTextContent(
      "Signed in on 28 December with your password · ends after a day without use",
    );
    const here = screen.getByText("Firefox on Linux").closest(".settings-line");
    expect(here).toHaveTextContent(
      "You are using it now · 192.168.1.20, at home",
    );
    expect(here).toHaveTextContent("ends on 29 January 2027");
    expect(within(here as HTMLElement).queryByRole("button")).toBeNull();
    expect(here).toHaveTextContent("this device");
  });

  it("signs one out with a code, and the next one without", async () => {
    const other = { ...CHROME, id: "phone", device: "Safari on an iPhone" };
    const server = fakeOwnPage({ sign_ins: [HERE, CHROME, other] });
    show("?page=you&open=devices");
    fireEvent.click(
      await screen.findByRole("button", { name: "Sign out Chrome on Windows" }),
    );
    const dialog = screen.getByRole("dialog", {
      name: "Sign out Chrome on Windows?",
    });
    expect(within(dialog).getByLabelText(CODE)).toHaveFocus();

    // Nothing typed, then a wrong one: said at the field, which is emptied.
    press("Sign it out");
    expect(server.sent).toEqual([]);
    expect(screen.getByRole("alert")).toHaveTextContent("six digits");
    type(CODE, "000000");
    press("Sign it out");
    expect(await screen.findByText("That code isn't right.")).toBeVisible();
    expect(screen.getByLabelText(CODE)).toHaveValue("");

    type(CODE, RIGHT_CODE);
    press("Sign it out");
    expect(await screen.findByRole("status")).toHaveTextContent(
      "Chrome on Windows is signed out.",
    );
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(server.sent.at(-1)).toEqual([
      "sign-ins/end",
      { id: "chrome", proof: RIGHT_CODE },
    ]);

    // What it did stays until it is closed.
    press("Close");
    expect(screen.queryByRole("status")).toBeNull();

    press("Sign out Safari on an iPhone");
    expect(screen.queryByLabelText(CODE)).toBeNull();
    press("Sign it out");
    expect(await screen.findByRole("status")).toHaveTextContent(
      "Safari on an iPhone is signed out.",
    );
    expect(server.sent.at(-1)).toEqual(["sign-ins/end", { id: "phone" }]);
  });

  it("signs out everywhere else", async () => {
    const server = fakeOwnPage();
    show("?page=you&open=devices");
    fireEvent.click(
      await screen.findByRole("button", { name: "Sign out everywhere else" }),
    );
    const dialog = screen.getByRole("dialog");
    expect(dialog).toHaveTextContent(
      "Chrome on Windows is signed out at once.",
    );
    type(CODE, RIGHT_CODE);
    fireEvent.click(
      within(dialog).getByRole("button", { name: "Sign out everywhere else" }),
    );
    expect(await screen.findByRole("status")).toHaveTextContent(
      "You are signed out everywhere except here.",
    );
    expect(server.page.sign_ins).toEqual([HERE]);
  });

  it("asks again when the proof ran out while the question stood", async () => {
    const server = fakeOwnPage({ proved_until: "2026-12-30T10:15:00Z" });
    show("?page=you&open=devices");
    fireEvent.click(
      await screen.findByRole("button", { name: "Sign out Chrome on Windows" }),
    );
    expect(screen.queryByLabelText(CODE)).toBeNull();
    server.page = { ...server.page, proved_until: null };
    press("Sign it out");
    expect(await screen.findByText("Type your code first.")).toBeVisible();
    await waitFor(() => expect(screen.getByLabelText(CODE)).toHaveFocus());
    type(CODE, RIGHT_CODE);
    press("Sign it out");
    expect(await screen.findByRole("status")).toBeVisible();
  });
});

describe("how you sign in", () => {
  const openPassword = async () => {
    show("?page=you&open=sign-in");
    expect(
      await screen.findByText(
        "Changed on 3 November. It is your only way in, so it can't be removed.",
      ),
    ).toBeVisible();
    press("Change your password");
  };

  it("changes the password and signs the other devices out", async () => {
    const server = fakeOwnPage();
    await openPassword();
    press("Change password");
    expect(screen.getByRole("alert")).toHaveTextContent(
      "Type the password you have now.",
    );
    type("Current password", "not it at all");
    type("New password", "short");
    press("Change password");
    expect(screen.getByLabelText("New password")).toHaveFocus();
    expect(server.sent).toEqual([]);

    type("New password", "a few words in a row");
    type(CODE, RIGHT_CODE);
    press("Change password");
    expect(
      await screen.findByText("That isn't your current password."),
    ).toBeVisible();
    // The code was right, so it is not asked for again; the rest stays typed.
    expect(screen.queryByLabelText(CODE)).toBeNull();
    expect(screen.getByLabelText("New password")).toHaveValue(
      "a few words in a row",
    );

    type("Current password", RIGHT_PASSWORD);
    press("Change password");
    expect(await screen.findByRole("status")).toHaveTextContent(
      "Your password is changed. Your other devices are signed out.",
    );
    expect(server.sent.at(-1)).toEqual([
      "password",
      {
        current_password: RIGHT_PASSWORD,
        new_password: "a few words in a row",
        sign_out_others: true,
      },
    ]);
    expect(screen.getByTestId("address")).toHaveTextContent("open=sign-in");
  });

  it("waits after too many wrong tries, with the code still asked for", async () => {
    const server = fakeOwnPage();
    server.slowedFor = 30;
    await openPassword();
    type("Current password", "not it at all");
    type("New password", "a few words in a row");
    type(CODE, RIGHT_CODE);
    press("Change password");
    expect(await screen.findByText(TOO_MANY_TRIES)).toBeVisible();
    expect(
      screen.getByRole("button", { name: "Try again in 30 s" }),
    ).toBeDisabled();
    expect(screen.getByLabelText(CODE)).toHaveValue("");
    expect(screen.getByLabelText("New password")).toHaveValue(
      "a few words in a row",
    );
    vi.setSystemTime(new Date("2026-12-30T10:00:31Z"));
    expect(
      await screen.findByRole("button", { name: "Change password" }),
    ).toBeEnabled();
    expect(screen.queryByText(TOO_MANY_TRIES)).toBeNull();
  });

  it("waits in a dialog as well", async () => {
    const server = fakeOwnPage();
    server.slowedFor = 12;
    show("?page=you&open=devices");
    fireEvent.click(
      await screen.findByRole("button", { name: "Sign out Chrome on Windows" }),
    );
    type(CODE, RIGHT_CODE);
    press("Sign it out");
    expect(await screen.findByText(TOO_MANY_TRIES)).toBeVisible();
    expect(
      screen.getByRole("button", { name: "Try again in 12 s" }),
    ).toBeDisabled();
  });

  it("leaves the other devices signed in when that is unticked", async () => {
    const server = fakeOwnPage({ proved_until: "2026-12-30T10:15:00Z" });
    await openPassword();
    fireEvent.click(
      screen.getByRole("checkbox", { name: /Sign out my other devices/ }),
    );
    type("Current password", RIGHT_PASSWORD);
    type("New password", "a few words in a row");
    press("Change password");
    expect(await screen.findByRole("status")).toHaveTextContent(
      /^Your password is changed\.Close$/,
    );
    expect(server.sent.at(-1)?.[1].sign_out_others).toBe(false);
    expect(server.page.sign_ins).toHaveLength(2);
  });

  it("asks for the old code before it opens the move to a new phone", async () => {
    const server = fakeOwnPage();
    show("?page=you&open=sign-in");
    fireEvent.click(await screen.findByRole("button", { name: "New phone" }));
    const dialog = screen.getByRole("dialog", { name: CODE });
    expect(screen.getByTestId("address")).toHaveTextContent("open=sign-in");
    // The sixth digit sends it.
    const field = within(dialog).getByRole("textbox", { name: CODE });
    fireEvent.change(field, { target: { value: "000000" } });
    expect(await screen.findByText("That code isn't right.")).toBeVisible();
    fireEvent.change(field, { target: { value: RIGHT_CODE } });
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());

    expect(
      await screen.findByText(/Open an authenticator app on the new phone/),
    ).toBeVisible();
    type("Six digits from the new phone", "654321");
    press("Use the new phone");
    expect(await screen.findByRole("status")).toHaveTextContent(
      "Codes now come from the new phone. The old one no longer works. Your other devices are signed out.",
    );
    expect(server.sent.at(-1)).toEqual([
      "authenticator",
      {
        authenticator_key: "ABCDEFGHIJKLMNOPQRSTUVWXYZ234567",
        authenticator_code: "654321",
        sign_out_others: true,
      },
    ]);
  });

  it("asks for the old code first too when a proof read earlier ran out", async () => {
    fakeOwnPage({ proved_until: "2026-12-30T10:15:00Z" });
    show("?page=you&open=sign-in");
    const newPhone = await screen.findByRole("button", { name: "New phone" });
    vi.setSystemTime(new Date("2026-12-30T10:15:00Z"));
    fireEvent.click(newPhone);
    expect(screen.getByRole("dialog", { name: CODE })).toBeVisible();
  });

  it("stays out of the way when the answer comes after the reader left", async () => {
    const server = fakeOwnPage({ proved_until: "2026-12-30T10:15:00Z" });
    render(
      <MemoryRouter initialEntries={["/settings?page=you&open=password"]}>
        <Routes>
          <Route path="/settings" element={<YourSignIn />} />
          <Route path="/note" element={<p>A note</p>} />
        </Routes>
        <Link to="/note">Leave</Link>
        <Address />
      </MemoryRouter>,
    );
    fireEvent.change(await screen.findByLabelText("Current password"), {
      target: { value: RIGHT_PASSWORD },
    });
    type("New password", "a few words in a row");
    press("Change password");
    fireEvent.click(screen.getByText("Leave"));
    await waitFor(() =>
      expect(server.page.password?.changed_at).toBe("2026-12-30T10:00:00Z"),
    );
    await new Promise((done) => setTimeout(done, 50));
    expect(screen.getByText("A note")).toBeVisible();
    expect(screen.getByTestId("address")).toBeEmptyDOMElement();
  });

  it("does not move a reader who went to another part", async () => {
    const server = fakeOwnPage({ proved_until: "2026-12-30T10:15:00Z" });
    show("?page=you&open=password");
    fireEvent.change(await screen.findByLabelText("Current password"), {
      target: { value: RIGHT_PASSWORD },
    });
    type("New password", "a few words in a row");
    press("Change password");
    press("‹ Back");
    press("‹ Your sign-in and agent keys");
    await waitFor(() =>
      expect(server.page.password?.changed_at).toBe("2026-12-30T10:00:00Z"),
    );
    await screen.findByText(/^Your password is changed/);
    expect(screen.getByTestId("address")).not.toHaveTextContent("open=");
  });

  it("goes by the server's clock when this one is fast", async () => {
    fakeOwnPage({ proved_until: "2026-12-30T10:15:00Z" });
    vi.setSystemTime(new Date("2026-12-30T11:00:00Z"));
    const answer = vi.mocked(fetch).getMockImplementation()!;
    vi.mocked(fetch).mockImplementation(async (...asked) => {
      const response = await answer(...asked);
      response.headers.set("Date", "Wed, 30 Dec 2026 10:00:00 GMT");
      return response;
    });
    show("?page=you&open=sign-in");
    fireEvent.click(await screen.findByRole("button", { name: "New phone" }));
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(screen.getByTestId("address")).toHaveTextContent("open=new-phone");
  });

  it("leaves the old phone as it is when the code is not given", async () => {
    fakeOwnPage();
    show("?page=you&open=new-phone");
    const dialog = await screen.findByRole("dialog", { name: CODE });
    fireEvent.click(within(dialog).getByRole("button", { name: "Cancel" }));
    await waitFor(() =>
      expect(screen.getByTestId("address")).toHaveTextContent("open=sign-in"),
    );
    expect(screen.queryByRole("dialog")).toBeNull();
  });
});

describe("an account at the outside sign-in service (#1047)", () => {
  const NORA_THERE = { service: "Pocket ID", account: "nora", waiting: false };
  const inDialog = () => within(screen.getByRole("dialog"));
  const answer = (name: string) =>
    fireEvent.click(inDialog().getByRole("button", { name }));
  const lineOf = (title: string) =>
    screen.getByText(title).closest(".settings-line");

  it("is connected with a proof, by a trip to the service", async () => {
    const server = fakeOwnPage({ sign_in_service: "Pocket ID" });
    show("?page=you&open=sign-in");
    expect(
      (await screen.findByText("Password")).parentElement,
    ).toHaveTextContent("It is your only way in");
    press("Connect Pocket ID");
    expect(inDialog().getByText(/You sign in at Pocket ID/)).toHaveTextContent(
      "After that, your password and your Pocket ID account both let you in.",
    );
    type(CODE, RIGHT_CODE);
    answer("Go to Pocket ID");
    await waitFor(() => expect(window.location.hash).toBe("#at-the-service"));
    expect(server.sent).toEqual([
      ["sign-in-service/leave", { proof: RIGHT_CODE, another_account: false }],
    ]);
    expect(noted()).toEqual({
      to: "/settings?page=you&open=sign-in",
      purpose: "tie",
      keep: false,
    });
    // Back there brings the reader to the page as it was.
    fireEvent(window, new PageTransitionEvent("pageshow", { persisted: true }));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
  });

  it("says why a trip connected nothing, in the same question", async () => {
    const server = fakeOwnPage({ sign_in_service: "Pocket ID" });
    noteTripFailure({
      message: "That account is taken.",
      purpose: "tie",
      taken: true,
    });
    show("?page=you&open=sign-in");
    const dialog = await screen.findByRole("dialog");
    expect(within(dialog).getByRole("alert")).toHaveTextContent(
      "That account is taken.",
    );
    // The same one would come back otherwise.
    fireEvent.change(inDialog().getByRole("textbox"), {
      target: { value: RIGHT_CODE },
    });
    answer("Go to Pocket ID");
    await waitFor(() =>
      expect(server.sent).toEqual([
        ["sign-in-service/leave", { proof: RIGHT_CODE, another_account: true }],
      ]),
    );
    cleanup();

    noteTripFailure({ message: "That took too long.", purpose: "tie" });
    show("?page=you&open=sign-in");
    await screen.findByRole("dialog");
    answer("Cancel");
    press("Connect Pocket ID");
    expect(inDialog().queryByRole("alert")).toBeNull();
    cleanup();
    expect(tripFailure()).toBeNull();
  });

  it("says why a trip connected nothing once the service is gone", async () => {
    fakeOwnPage({ sign_in_service: null });
    noteTripFailure({ message: "No service is connected.", purpose: "tie" });
    show("?page=you&open=sign-in");
    expect(await screen.findByText("No service is connected.")).toBeVisible();
    press("Close");
    expect(screen.queryByText("No service is connected.")).toBeNull();
  });

  it("says so when the service is gone before the trip begins", async () => {
    const server = fakeOwnPage({ sign_in_service: "Pocket ID" });
    show("?page=you&open=sign-in");
    await screen.findByText("Password");
    press("Connect Pocket ID");
    const answers = vi.mocked(fetch).getMockImplementation()!;
    vi.mocked(fetch).mockImplementation(async (...asked) => {
      if (String(asked[0]).endsWith("/me/sign-in-service/leave")) {
        server.page = { ...server.page, sign_in_service: null };
        return new Response(
          JSON.stringify({
            code: "no_sign_in_service",
            error: "No service is connected.",
          }),
          { status: 409 },
        );
      }
      return answers(...asked);
    });
    type(CODE, RIGHT_CODE);
    answer("Go to Pocket ID");
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(screen.getByText("No service is connected.")).toBeVisible();
  });

  it("replaces only one whose service is gone", async () => {
    fakeOwnPage({ sign_in_service: "Pocket ID", tie: NORA_THERE });
    noteTripFailure({ message: "Remove that one first.", purpose: "tie" });
    show("?page=you&open=sign-in");
    expect(await screen.findByRole("dialog")).toHaveTextContent(
      "Remove that one first.",
    );
    expect(inDialog().queryByText(/It replaces/)).toBeNull();
  });

  it("is named, and goes with the devices that came in through it", async () => {
    const server = fakeOwnPage({
      sign_in_service: "Pocket ID",
      tie: NORA_THERE,
      sign_ins: [HERE, { ...CHROME, way_in: "service" }],
    });
    show();
    expect(
      await screen.findByRole("button", { name: /How you sign in/ }),
    ).toHaveTextContent(
      "A password, a code from your phone and Pocket ID: nora",
    );
    press(/How you sign in/);
    expect(lineOf("Password")).not.toHaveTextContent("only way in");
    expect(lineOf("Pocket ID: nora")).toHaveTextContent(
      "Your account there also lets you in here.",
    );
    press("Remove Pocket ID");
    expect(screen.getByRole("dialog")).toHaveTextContent(
      "This device came in through it and is signed out: Chrome on Windows.",
    );
    type(CODE, RIGHT_CODE);
    answer("Remove it");
    expect(await screen.findByText("Pocket ID is removed.")).toBeVisible();
    expect(server.sent).toEqual([
      ["sign-in-service/remove", { proof: RIGHT_CODE }],
    ]);
    expect(
      screen.getByRole("button", { name: "Connect Pocket ID" }),
    ).toBeVisible();
  });

  it("cannot be removed while it is the only way in", async () => {
    fakeOwnPage({
      sign_in_service: "Pocket ID",
      tie: { service: "Pocket ID", waiting: false },
      password: null,
    } as unknown as Partial<OwnPage>);
    show("?page=you&open=sign-in");
    await screen.findByText("Pocket ID: connected");
    expect(lineOf("Pocket ID: connected")).toHaveTextContent(
      "It is your only way in, so it can't be removed.",
    );
    expect(screen.queryByRole("button", { name: /Remove/ })).toBeNull();
  });

  it("waits when its service is no longer connected, and can be replaced", async () => {
    fakeOwnPage({
      sign_in_service: "Pocket ID",
      tie: { service: "Authelia", account: "ines.m", waiting: true },
    });
    show();
    const line = await screen.findByRole("button", { name: /How you sign in/ });
    expect(line).toHaveTextContent("A password and a code from your phone");
    expect(line).toHaveTextContent("Authelia waiting");
    fireEvent.click(line);
    expect(lineOf("Authelia: ines.m")).toHaveTextContent(
      "Authelia is no longer connected to this server, so this opens nothing for now.",
    );
    press("Connect Pocket ID");
    expect(screen.getByRole("dialog")).toHaveTextContent(
      "It replaces Authelia, which this server no longer uses.",
    );
    answer("Cancel");
    press("Remove Authelia");
    expect(screen.getByRole("dialog")).toHaveTextContent(
      "Nothing changes today, because Authelia is no longer connected to this server.",
    );
  });
});

describe("someone an admin excused from a code", () => {
  it("stops using theirs with a password of 15 characters", async () => {
    const server = fakeOwnPage({ code_needed: false });
    show("?page=you&open=sign-in");
    fireEvent.click(
      await screen.findByRole("button", { name: "Stop using it" }),
    );
    type("New password", "fourteen chars");
    press("Stop using it");
    expect(screen.getByRole("alert")).toHaveTextContent(
      "Use at least 15 characters.",
    );
    expect(server.sent).toEqual([]);

    type("New password", "fifteen chars!!");
    type(CODE, RIGHT_CODE);
    press("Stop using it");
    expect(await screen.findByRole("status")).toHaveTextContent(
      "Hatchdoor no longer asks you for a code. Your new password is saved.",
    );
    expect(server.sent).toEqual([
      [
        "authenticator/remove",
        {
          new_password: "fifteen chars!!",
          sign_out_others: true,
          proof: RIGHT_CODE,
        },
      ],
    ]);
    expect(
      screen.getByText(
        "An admin decided you don't need one. With a code, a password of 8 characters is enough.",
      ),
    ).toBeVisible();
  });

  it("gives their password as the proof, and can start using a code", async () => {
    const server = fakeOwnPage({ code_needed: false, authenticator: null });
    show("?page=you&open=sign-in");
    fireEvent.click(await screen.findByRole("button", { name: "Set one up" }));
    expect(screen.queryByLabelText(CODE)).toBeNull();
    const dialog = within(screen.getByRole("dialog"));
    fireEvent.change(dialog.getByLabelText("Your password"), {
      target: { value: RIGHT_PASSWORD },
    });
    fireEvent.click(dialog.getByRole("button", { name: "Go on" }));
    expect(
      await screen.findByRole("heading", {
        name: "Set up a code from your phone",
      }),
    ).toBeVisible();
    fireEvent.change(
      await screen.findByRole("textbox", { name: /Six digits/ }),
      {
        target: { value: RIGHT_CODE },
      },
    );
    press("Start using codes");
    expect(await screen.findByRole("status")).toHaveTextContent(
      "Hatchdoor asks for a code from now on.",
    );
    expect(server.sent[0]).toEqual(["proof", { proof: RIGHT_PASSWORD }]);
  });

  it("chooses a password of 15 characters while it stands alone", async () => {
    fakeOwnPage({ code_needed: false, authenticator: null });
    show("?page=you&open=password");
    expect(await screen.findByLabelText("Current password")).toBeVisible();
    type("Current password", RIGHT_PASSWORD);
    type("New password", "fourteen chars");
    press("Change password");
    expect(screen.getByRole("alert")).toHaveTextContent(
      "Use at least 15 characters.",
    );
  });

  it("asks the password once where it is the proof as well", async () => {
    fakeOwnPage({ code_needed: false, authenticator: null });
    show("?page=you&open=password");
    await screen.findByLabelText("Current password");
    expect(screen.queryByLabelText("Your password")).toBeNull();
    type("Current password", "not this one");
    type("New password", "fifteen chars!!");
    press("Change password");
    expect(await screen.findByRole("alert")).toBeVisible();
    expect(screen.getByLabelText("Current password")).toHaveFocus();
    expect(screen.queryByLabelText("Your password")).toBeNull();
    type("Current password", RIGHT_PASSWORD);
    press("Change password");
    expect(await screen.findByText(/Your password is changed\./)).toBeVisible();
  });
});

it("offers nobody who needs a code to stop using it", async () => {
  fakeOwnPage();
  show("?page=you&open=no-code");
  expect(await screen.findByText(/Set up on 3 November/)).toBeVisible();
  expect(screen.queryByRole("button", { name: "Stop using it" })).toBeNull();
});

it("knows who signed in last, in this tab or another", async () => {
  const fetchMock = vi.spyOn(globalThis, "fetch");
  const signedIn = (name: string) =>
    fetchMock.mockResolvedValueOnce(
      new Response(
        JSON.stringify({
          state: "signed_in",
          person: { id: `id-${name}`, sign_in_name: name, admin: true },
        }),
      ),
    );
  signedIn("lotte");
  await readSession();
  window.localStorage.setItem("hatchdoor.signedInAs", "bram");
  expect(lastSignedInAs()).toBe("bram");

  // A browser with no room left forgets, and this tab still knows.
  signedIn("charlotte");
  const full = vi.spyOn(Storage.prototype, "setItem").mockImplementation(() => {
    throw new DOMException("Full", "QuotaExceededError");
  });
  await readSession();
  full.mockRestore();
  expect(lastSignedInAs()).toBe("charlotte");
});

describe("living without a password (#1048)", () => {
  const NORA_THERE = { service: "Pocket ID", account: "nora", waiting: false };
  const TIED = { sign_in_service: "Pocket ID", tie: NORA_THERE };
  const ALONE = { ...TIED, password: null, authenticator: null };
  const PROVED = { proved_until: "2026-12-30T10:15:00Z" };
  const WAYS = "?page=you&open=sign-in";
  const lineOf = (title: string) =>
    screen.getByText(title).closest<HTMLElement>(".settings-line")!;
  const answer = (name: string) =>
    fireEvent.click(
      within(screen.getByRole("dialog")).getByRole("button", { name }),
    );

  it("takes the password away, with the devices that came in with it", async () => {
    const server = fakeOwnPage({
      ...TIED,
      sign_ins: [HERE, CHROME, { ...CHROME, id: "ff", way_in: "service" }],
    });
    show(WAYS);
    fireEvent.click(
      await screen.findByRole("button", { name: "Remove your password" }),
    );
    const dialog = screen.getByRole("dialog", {
      name: "Remove your password?",
    });
    expect(dialog).toHaveTextContent(
      "If Pocket ID stops working, you need another admin, or the command on the server, to get in.",
    );
    expect(dialog).toHaveTextContent(
      "This device came in with it and is signed out: Chrome on Windows.",
    );
    type(CODE, RIGHT_CODE);
    answer("Remove password");
    expect(
      await screen.findByText(
        "Your password is removed. You sign in with Pocket ID.",
      ),
    ).toBeVisible();
    expect(server.sent).toEqual([["password/remove", { proof: RIGHT_CODE }]]);
    expect(lineOf("Password")).toHaveTextContent(
      "You have none. Pocket ID is your only way in.",
    );
    // The longer password that takes a code's place would be a new way in.
    expect(screen.queryByRole("button", { name: "Stop using it" })).toBeNull();
  });

  it("keeps the last way in", async () => {
    fakeOwnPage({ ...TIED, tie: { ...NORA_THERE, waiting: true } });
    show(WAYS);
    await screen.findByText("Password");
    expect(lineOf("Password")).toHaveTextContent("only way in");
    expect(
      screen.queryByRole("button", { name: "Remove your password" }),
    ).toBeNull();
  });

  it("adds a password", async () => {
    const server = fakeOwnPage({ ...ALONE, ...PROVED });
    show(WAYS);
    fireEvent.click(
      await screen.findByRole("button", { name: "Choose one: a password" }),
    );
    expect(lineOfCode()).toBeNull();
    expect(
      screen.getByText(/With a password you can also sign in/),
    ).toHaveTextContent("which you set up at your next sign-in");
    type("Password", "foxes");
    press("Save password");
    expect(screen.getByRole("alert")).toHaveTextContent(
      "Use at least 8 characters.",
    );
    type("Password", "three brown foxes");
    press("Save password");
    expect(
      await screen.findByText(
        "Your password is saved. You can now sign in with it too.",
      ),
    ).toBeVisible();
    expect(server.sent).toEqual([
      ["password", { new_password: "three brown foxes" }],
    ]);
  });
  const lineOfCode = () => screen.queryByText("Code from your phone");

  it("asks for a sign-in at the service before anything is typed", async () => {
    const server = fakeOwnPage(ALONE);
    show("?page=you&open=password");
    const QUESTION = { name: "Sign in at Pocket ID once more" };
    expect(await screen.findByRole("dialog", QUESTION)).toHaveTextContent(
      "You won't be asked again for 15 minutes.",
    );
    expect(screen.queryByText(/is not kept/)).toBeNull();
    answer("Cancel");
    expect(screen.queryByRole("dialog")).toBeNull();
    // The form does not go without it.
    type("Password", "three brown foxes");
    press("Save password");
    expect(screen.getByRole("dialog", QUESTION)).toHaveTextContent(
      "What you filled in on this form is not kept.",
    );
    answer("Go to Pocket ID");
    await waitFor(() => expect(window.location.hash).toBe("#at-the-service"));
    expect(server.sent).toEqual([["proof/leave", {}]]);
    expect(noted().purpose).toBe("proof");
  });

  it("says after a question that a sign-in comes next, then asks", async () => {
    const server = fakeOwnPage({ ...ALONE, sign_ins: [HERE, CHROME] });
    show("?page=you&open=devices");
    fireEvent.click(
      await screen.findByRole("button", { name: "Sign out everywhere else" }),
    );
    const QUESTION = { name: "Sign out everywhere else?" };
    expect(screen.getByRole("dialog", QUESTION)).toHaveTextContent(
      "Next, you sign in at Pocket ID once more.",
    );
    answer("Sign out everywhere else");
    expect(
      screen.getByRole("dialog", { name: "Sign in at Pocket ID once more" }),
    ).toBeVisible();
    answer("Cancel");
    expect(screen.getByRole("dialog", QUESTION)).toBeVisible();
    expect(server.sent).toEqual([]);
  });

  it("tells of settings that a trip there would lose", async () => {
    fakeOwnPage(ALONE);
    renderHook(() => useNoteUnsavedSettings(true));
    show("?page=you&open=password");
    expect(await screen.findByRole("dialog")).toHaveTextContent(
      "The settings you changed and haven't saved yet are lost if you go.",
    );
  });

  it("does not send anyone to a service that is gone", async () => {
    fakeOwnPage({ ...ALONE, tie: { ...NORA_THERE, waiting: true } });
    show("?page=you&open=password");
    expect(await screen.findByRole("dialog")).toHaveTextContent(
      "Ask an admin for a reset link",
    );
    expect(screen.queryByRole("button", { name: /^Go to/ })).toBeNull();
  });

  it("lets somebody who forgot their password take it off with a sign-in there", async () => {
    const server = fakeOwnPage({
      ...TIED,
      authenticator: null,
      code_needed: false,
    });
    show("?page=you&open=password");
    fireEvent.click(await screen.findByRole("button", { name: "remove it" }));
    expect(
      await screen.findByRole("dialog", { name: "Remove your password?" }),
    ).toBeVisible();
    answer("Sign in at Pocket ID once more");
    answer("Go to Pocket ID");
    await waitFor(() => expect(server.sent).toEqual([["proof/leave", {}]]));
  });
});
