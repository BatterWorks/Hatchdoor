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
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { stopTheClock } from "../../test/ownPageServer";
import { NORA, RIGHT_CODE } from "../../test/peopleServer";
import { fakeSecurity, HIDDEN, PLAIN } from "../../test/securityServer";
import { readSession } from "../signing-in/signInApi";
import { PlainHttpNote, SecurityPage, useSecurityNews } from ".";
import type { SecurityEvent } from "./security";

beforeEach(() => {
  stopTheClock();
});

afterEach(() => {
  cleanup();
  vi.useRealTimers();
  vi.restoreAllMocks();
  window.localStorage.clear();
});

function Address() {
  const { search } = useLocation();
  return <p data-testid="address">{search}</p>;
}

const show = (open?: string) =>
  render(
    <MemoryRouter
      initialEntries={[`/settings?page=security${open ? `&open=${open}` : ""}`]}
    >
      <SecurityPage />
      <Address />
    </MemoryRouter>,
  );
const press = (name: string | RegExp) =>
  fireEvent.click(screen.getByRole("button", { name }));
const type = (label: string, value: string) =>
  fireEvent.change(screen.getByLabelText(label), { target: { value } });
const inDialog = () => within(screen.getByRole("dialog"));
const answer = (name: string) =>
  fireEvent.click(inDialog().getByRole("button", { name }));
const lineOf = (text: string | RegExp) =>
  screen.getByText(text).closest(".settings-line");
const CODE = "The code from your phone";
const checks = async () => {
  const list = await screen.findByRole("list");
  return within(list)
    .getAllByRole("button")
    .map((line) => line.querySelector("b")?.textContent);
};
const MADE_ADMIN: SecurityEvent = {
  at: "2026-12-29T10:00:00Z",
  what: "admin_made",
  by: "nora",
  person: "ines",
  is_new: true,
};

describe("the checklist", () => {
  it("says that everything is in order over HTTPS", async () => {
    fakeSecurity();
    show();
    expect(await screen.findByText("Everything is in order.")).toBeVisible();
    expect(await checks()).toEqual([
      "Nobody is guessing passwords",
      "Everyone needs a code from their phone",
      "A sign-in ends after 30 days at most",
      "Connections are encrypted",
      "Agents may only read",
    ]);
    expect(screen.queryByRole("img", { name: "Needs a look" })).toBeNull();
    press(/A sign-in ends/);
    expect(screen.getByTestId("address")).toHaveTextContent("open=codes");
    expect(screen.getByRole("heading", { name: "Signing in" })).toHaveFocus();
  });

  it("counts a connection without encryption, and puts it first", async () => {
    fakeSecurity({ arrival: PLAIN });
    show();
    expect(await screen.findByText("One thing to look at.")).toBeVisible();
    expect((await checks())[0]).toBe("Connections aren't encrypted");
  });

  it.each([
    ["", "A proxy in front isn't named"],
    ["10.0.0.9", "The wrong proxy is named"],
  ])(
    "tells of a proxy that hides visitors, with '%s' named",
    async (named, title) => {
      fakeSecurity({
        arrival: HIDDEN,
        values: { HATCHDOOR_TRUSTED_PROXY: named },
      });
      show();
      expect((await checks())[0]).toBe(title);
    },
  );

  it("names who is being guessed at, and each thing that is new", async () => {
    fakeSecurity({
      events: [
        {
          at: "2026-12-30T08:00:00Z",
          what: "guessing",
          person: "tomas",
          tries: 1504,
          is_new: true,
        },
        MADE_ADMIN,
      ],
      wrong_tries: {
        passwords: 1504,
        names: [
          {
            person_id: "id-tomas",
            sign_in_name: "tomas",
            has_code: false,
            tries: 1504,
            lately: 1500,
          },
        ],
      },
    });
    show();
    expect(await screen.findByText("2 things to look at.")).toBeVisible();
    expect((await checks()).slice(0, 2)).toEqual([
      "Someone is guessing passwords",
      "nora made ines an admin.",
    ]);
    expect(
      screen.getByText("1,500 tries on tomas since yesterday."),
    ).toBeVisible();
  });

  it("does not call many tries few when no name had many lately", async () => {
    fakeSecurity({ wrong_tries: { passwords: 125 } });
    show();
    expect(
      await screen.findByText(
        "125 wrong tries in 30 days. No name had many since yesterday.",
      ),
    ).toBeVisible();
  });

  it("says that it cannot be read, and reads it again", async () => {
    const server = fakeSecurity();
    server.isAway = true;
    show();
    expect(await screen.findByRole("alert")).toHaveTextContent(
      "Could not read how this server is protected.",
    );
    server.isAway = false;
    press("Try again");
    expect(await screen.findByText("Everything is in order.")).toBeVisible();
  });
});

describe("what was tried", () => {
  it("shows names that exist, and only counts the others", async () => {
    fakeSecurity({
      wrong_tries: {
        passwords: 12,
        made_to_wait: 1,
        nobody: 7,
        names: [
          {
            person_id: "id-tomas",
            sign_in_name: "tomas",
            has_code: true,
            tries: 5,
            lately: 0,
          },
        ],
      },
    });
    show("lately");
    expect(await screen.findByText("12")).toBeVisible();
    expect(screen.getByText(/In the last 30 days/)).toHaveTextContent(
      "In the last 30 days. 1 try had to wait after too many wrong ones. Nobody gets locked out.",
    );
    expect(lineOf("Names nobody here has")).toHaveTextContent("7 tries");
    expect(lineOf("tomas")).toHaveTextContent(
      "Has a code too, so a guessed password isn't enough.",
    );
    press("tomas");
    expect(screen.getByTestId("address")).toHaveTextContent(
      "?page=people&person=id-tomas",
    );
  });

  it("signs everyone out after a proof, and says who stays", async () => {
    const server = fakeSecurity();
    show("lately");
    await screen.findByText("If you think someone got in");
    press("Sign everyone out");
    await waitFor(() => expect(screen.getByLabelText(CODE)).toBeVisible());
    type(CODE, RIGHT_CODE);
    answer("Sign everyone out");
    expect(
      await screen.findByText("Everyone is signed out, except you here."),
    ).toBeVisible();
    expect(server.sent).toEqual([
      ["/api/v1/security/sign-everyone-out", { proof: RIGHT_CODE }],
    ]);
  });

  it("keeps what was new marked for this visit, and not for the next", async () => {
    const server = fakeSecurity({ events: [MADE_ADMIN] });
    const { unmount } = show("lately");
    expect(await screen.findByText("New since you last looked")).toBeVisible();
    await waitFor(() =>
      expect(server.sent).toEqual([
        ["/api/v1/security/seen", { as_of: "2026-12-30T10:00:00Z" }],
      ]),
    );
    // A change reads the page again. The mark is still there.
    press("‹ Security");
    expect(await screen.findByText("One thing to look at.")).toBeVisible();
    unmount();

    show("lately");
    expect(await screen.findByText("Before that")).toBeVisible();
    expect(screen.queryByText("New since you last looked")).toBeNull();
  });
});

describe("signing in", () => {
  it("lets people choose about the code after a proof", async () => {
    const server = fakeSecurity();
    show("codes");
    const toggle = { name: "Everyone needs a code from their phone" };
    fireEvent.click(await screen.findByRole("button", toggle));
    expect(screen.getByRole("dialog")).toHaveTextContent(
      "Admins always need a code, you included.",
    );
    type(CODE, RIGHT_CODE);
    server.report.without_a_code = ["bram"];
    answer("Let them choose");
    expect(
      await screen.findByText(
        "People who aren't admins now choose for themselves.",
      ),
    ).toBeVisible();
    expect(server.sent).toEqual([
      [
        "/api/settings",
        {
          updates: { HATCHDOOR_SECOND_STEP: "admins" },
          confirm: [],
          proof: RIGHT_CODE,
        },
      ],
    ]);
    expect(lineOf(toggle.name)).toHaveTextContent("bram has none.");

    fireEvent.click(screen.getByRole("button", toggle));
    expect(screen.getByRole("dialog")).toHaveTextContent(
      "bram has no code yet. They stay signed in, and set one up the next time they sign in.",
    );
    answer("Ask everyone");
    expect(await screen.findByRole("status")).toHaveTextContent(
      "Everyone needs a code from their phone.",
    );
  });

  it("shortens a sign-in to 1 to 30 days, without a proof", async () => {
    const server = fakeSecurity();
    show("codes");
    fireEvent.click(
      await screen.findByRole("button", {
        name: "Change how long a sign-in lasts",
      }),
    );
    for (const wrong of ["31", "0", "", "7.5"]) {
      type("Days", wrong);
      press("Save");
      expect(screen.getByRole("alert")).toHaveTextContent(
        "Pick a number from 1 to 30.",
      );
    }
    expect(server.sent).toEqual([]);
    type("Days", "7");
    press("Save");
    expect(
      await screen.findByText("A sign-in now lasts 7 days at most."),
    ).toBeVisible();
    expect(lineOf("How long a sign-in lasts")).toHaveTextContent(
      "7 days at most",
    );
  });

  it("shows no control for what the environment sets", async () => {
    fakeSecurity({ locked: ["HATCHDOOR_SECOND_STEP"] });
    show("codes");
    expect(await screen.findByText("set in .env")).toBeVisible();
    expect(
      screen.queryByRole("button", {
        name: "Everyone needs a code from their phone",
      }),
    ).toBeNull();
  });
});

describe("how people reach the server", () => {
  it("shows the address it sees, and turns on HTTPS only after a proof", async () => {
    const server = fakeSecurity({
      values: { HATCHDOOR_TRUSTED_PROXY: "172.20.0.2" },
    });
    show("reach");
    expect(await screen.findByText("192.168.1.20")).toBeVisible();
    expect(lineOf("Where you come from")).toHaveTextContent(
      "192.168.1.20, at home, over HTTPS. Your proxy reported this.",
    );
    press("HTTPS only");
    type(CODE, RIGHT_CODE);
    answer("Turn on HTTPS only");
    expect(
      await screen.findByText(
        "Hatchdoor now refuses anything without encryption.",
      ),
    ).toBeVisible();
    expect(server.values.HATCHDOOR_HTTPS_ONLY).toBe("true");
  });

  it("does not offer HTTPS only over plain HTTP", async () => {
    fakeSecurity({ arrival: PLAIN });
    show("reach");
    expect(
      await screen.findByRole("button", { name: "HTTPS only" }),
    ).toBeDisabled();
    expect(lineOf("HTTPS only")).toHaveTextContent(
      "open Hatchdoor at its https:// address first",
    );
  });

  it("still turns HTTPS only off over plain HTTP", async () => {
    fakeSecurity({ arrival: PLAIN, values: { HATCHDOOR_HTTPS_ONLY: "true" } });
    show("reach");
    expect(
      await screen.findByRole("button", { name: "HTTPS only" }),
    ).toBeEnabled();
  });

  it("takes the proxy it saw, and says where the reader is seen now", async () => {
    const server = fakeSecurity({ arrival: HIDDEN });
    show("reach");
    expect(await screen.findByText(/None named/)).toHaveTextContent(
      "None named. Requests come through 172.20.0.2, which says you are at 192.168.1.20. If that is your proxy, name it.",
    );
    press("Name it");
    press("Use that one");
    expect(screen.getByLabelText("Address of the proxy")).toHaveValue(
      "172.20.0.2",
    );
    expect(
      screen.getByText(/People at an https:\/\/ address may have to sign in/),
    ).toBeVisible();
    type(CODE, RIGHT_CODE);
    server.arrivalAfter = {
      ...HIDDEN,
      address: "192.168.1.20",
      proxy_is_named: true,
    };
    press("Save");
    expect(
      await screen.findByText(
        "Hatchdoor now sees you at 192.168.1.20. Is that your device? Then it's right.",
      ),
    ).toBeVisible();
    expect(screen.getByTestId("address")).toHaveTextContent("open=reach");
  });

  it("says so when requests come through another one, and what a range means", async () => {
    fakeSecurity({ arrival: HIDDEN });
    show("proxy");
    await screen.findByLabelText(CODE);
    type("Address of the proxy", "10.0.0.0/24");
    expect(
      screen.getByText(/Let only the proxy reach Hatchdoor's port/),
    ).toBeVisible();
    type("Address of the proxy", "10.0.0.9");
    type(CODE, RIGHT_CODE);
    press("Save");
    expect(await screen.findByRole("status")).toHaveTextContent(
      "Saved, but requests come through 172.20.0.2, not 10.0.0.9.",
    );
  });

  it("waits as long as the server says after too many wrong codes", async () => {
    const server = fakeSecurity();
    server.slowedFor = 24;
    show("proxy");
    await screen.findByLabelText(CODE);
    type("Address of the proxy", "10.0.0.9");
    type(CODE, "000000");
    press("Save");
    expect(
      await screen.findByRole("button", { name: "Try again in 24 s" }),
    ).toBeVisible();
  });

  it("keeps the form when the server refuses the address", async () => {
    const server = fakeSecurity();
    server.refusal = "Type an address in numbers, such as 172.20.0.2.";
    show("proxy");
    await screen.findByLabelText(CODE);
    type("Address of the proxy", "caddy");
    type(CODE, RIGHT_CODE);
    press("Save");
    expect(await screen.findByRole("alert")).toHaveTextContent(
      "Type an address in numbers, such as 172.20.0.2.",
    );
    expect(screen.getByLabelText("Address of the proxy")).toHaveFocus();
  });
});

describe("the mark", () => {
  const Mark = () => <p>{useSecurityNews() ? "marked" : "clear"}</p>;

  it("shows for an admin until the page is opened", async () => {
    fakeSecurity({ events: [MADE_ADMIN] });
    await act(async () => void (await readSession()));
    render(<Mark />);
    expect(await screen.findByText("marked")).toBeVisible();
    show();
    expect(await screen.findByText("clear")).toBeVisible();
  });

  it("is never looked up for anyone else", async () => {
    fakeSecurity({ events: [MADE_ADMIN] });
    const fetches = vi.mocked(globalThis.fetch);
    fetches.mockResolvedValueOnce(
      new Response(
        JSON.stringify({
          state: "signed_in",
          person: { ...NORA, admin: false },
        }),
      ),
    );
    await act(async () => void (await readSession()));
    fetches.mockClear();
    render(<Mark />);
    expect(screen.getByText("clear")).toBeVisible();
    expect(fetches).not.toHaveBeenCalled();
  });
});

it("says on a page over plain HTTP what HTTPS adds", () => {
  // These tests run at an http:// address.
  const note = () =>
    render(
      <MemoryRouter>
        <PlainHttpNote />
      </MemoryRouter>,
    );
  note();
  expect(
    screen.getByText(/Connections to this server aren't encrypted/),
  ).toBeVisible();
  expect(
    screen.getByRole("button", { name: /How to add HTTPS/ }),
  ).toBeVisible();
  cleanup();
  vi.stubGlobal("location", { ...window.location, protocol: "https:" });
  note();
  expect(screen.queryByText(/aren't encrypted/)).toBeNull();
  vi.unstubAllGlobals();
});
