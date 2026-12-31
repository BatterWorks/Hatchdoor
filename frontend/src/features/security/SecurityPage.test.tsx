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
import type { ConnectedService, SecurityEvent } from "./security";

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
      "No outside sign-in service",
      "Agents may only read",
      "Not a public demo",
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
  it("says so when the address it sees is that of a proxy nobody named", async () => {
    fakeSecurity({ arrival: HIDDEN });
    show("reach");
    await screen.findByText("Where you come from");
    expect(lineOf("Where you come from")).toHaveTextContent(
      "That is a program in front of Hatchdoor, not your device.",
    );
  });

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

const POCKET_ID: ConnectedService = {
  name: "Pocket ID",
  address: "https://id.example.org",
  client_id: "hatchdoor",
  strong_words: ["phr", "phrh", "mfa"],
  direct: false,
  set_on_server: false,
  people: 4,
  only_way_in: [],
};

describe("the outside sign-in service (#1047)", () => {
  const fill = () => {
    type("Name", "Pocket ID");
    type("Address", "https://id.example.org");
    type("Client ID", "hatchdoor");
    type("Client secret", "a secret of the service");
    type(CODE, RIGHT_CODE);
  };

  it("connects one, with the words an admin leaves, and offers to connect the reader's own account", async () => {
    const server = fakeSecurity();
    show("service");
    expect(await screen.findByText("None connected")).toBeVisible();
    press("Connect one");
    expect(screen.getByLabelText("Name")).toHaveFocus();
    await screen.findByLabelText(CODE);
    expect(
      screen.getByText(`${window.location.origin}/auth/callback`),
    ).toBeVisible();
    expect(
      screen.getByText(`${window.location.origin}/auth/signed-out`),
    ).toBeVisible();
    fill();
    press("Remove phrh");
    expect(screen.getByLabelText("Another word")).toHaveFocus();
    type("Another word", "user");
    press("Add");
    // One that is typed counts, added or not.
    type("Another word", "hwk");
    press("Connect");

    expect(
      await screen.findByText(/Pocket ID is connected\. Nobody uses it yet/),
    ).toBeVisible();
    expect(server.sent.at(-1)).toEqual([
      "/api/v1/security/sign-in-service",
      {
        name: "Pocket ID",
        address: "https://id.example.org",
        client_id: "hatchdoor",
        client_secret: "a secret of the service",
        strong_words: ["phr", "mfa", "user", "hwk"],
        proof: RIGHT_CODE,
      },
    ]);
    expect(lineOf("Pocket ID")).toHaveTextContent(
      "https://id.example.org · Nobody uses it yet",
    );
    press("Connect yours");
    expect(screen.getByTestId("address")).toHaveTextContent(
      "?page=you&open=sign-in",
    );
  });

  it("asks for what is missing, and puts a refusal at its field", async () => {
    const server = fakeSecurity();
    show("connect-service");
    await screen.findByLabelText(CODE);
    press("Connect");
    expect(screen.getByRole("alert")).toHaveTextContent(
      "Type the address of the service.",
    );
    expect(screen.getByLabelText("Address")).toHaveFocus();
    expect(server.sent).toEqual([]);

    server.serviceRefusal = {
      field: "address",
      error: "Nothing answered at https://id.example.org.",
    };
    fill();
    press("Connect");
    await waitFor(() =>
      expect(screen.getByRole("alert")).toHaveTextContent(
        "Nothing answered at https://id.example.org.",
      ),
    );
    expect(screen.getByLabelText("Address")).toHaveFocus();
    expect(screen.getByLabelText("Client secret")).toHaveValue(
      "a secret of the service",
    );
  });

  it("gives every address people use, and warns about a plain one", async () => {
    vi.stubGlobal("location", new URL("http://192.168.1.10:42824/settings"));
    fakeSecurity({ public_url: "https://notes.example.org" });
    show("connect-service");
    expect(
      await screen.findByText("https://notes.example.org/auth/callback"),
    ).toBeVisible();
    expect(
      screen.getByText("http://192.168.1.10:42824/auth/callback"),
    ).toBeVisible();
    expect(screen.getByText("ALLOW_INSECURE_CALLBACK_URLS=true")).toBeVisible();
    vi.unstubAllGlobals();
  });

  it("shows one the server's settings file names, without its secret", async () => {
    fakeSecurity({ service: { ...POCKET_ID, set_on_server: true } });
    // There is one at a time, so the form does not open.
    show("connect-service");
    const plaque = (await screen.findByText("Set on the server")).parentElement;
    expect(plaque).toHaveTextContent(
      "NamePocket IDAddresshttps://id.example.orgClient IDhatchdoorClient secretset",
    );
    expect(plaque).toHaveTextContent("In use4 people use it");
    expect(screen.getByText(/\/auth\/callback$/)).toBeVisible();
    expect(screen.getByText(/\/auth\/signed-out$/)).toBeVisible();
    expect(screen.queryByRole("textbox")).toBeNull();
    press("People and groups");
    expect(screen.getByTestId("address")).toHaveTextContent("?page=people");
  });

  it("sends people straight there, and shows them the sign-in page again (#1048)", async () => {
    const server = fakeSecurity({ service: POCKET_ID });
    show("service");
    const toggle = { name: "Go straight to Pocket ID" };
    fireEvent.click(await screen.findByRole("button", toggle));
    const dialog = screen.getByRole("dialog", {
      name: "Go straight to Pocket ID?",
    });
    expect(dialog).toHaveTextContent(
      "The password box stays at /sign-in, for the day Pocket ID is down.",
    );
    type(CODE, RIGHT_CODE);
    press("Go straight there");
    expect(await screen.findByText("Saved.")).toBeVisible();
    expect(screen.getByRole("button", toggle)).toHaveAttribute(
      "aria-pressed",
      "true",
    );

    fireEvent.click(screen.getByRole("button", toggle));
    expect(
      screen.getByRole("dialog", {
        name: "Show Hatchdoor's sign-in page again?",
      }),
    ).toHaveTextContent(
      "People then choose between their password and Pocket ID.",
    );
    press("Show it");
    await waitFor(() =>
      expect(screen.getByRole("button", toggle)).toHaveAttribute(
        "aria-pressed",
        "false",
      ),
    );
    const DIRECT = "/api/v1/security/sign-in-service/direct";
    expect(server.sent.filter(([to]) => to === DIRECT)).toEqual([
      [DIRECT, { direct: true, proof: RIGHT_CODE }],
      [DIRECT, { direct: false }],
    ]);
  });

  const CHANGE = "/api/v1/security/sign-in-service";

  it("changes one at the same address without a question, and keeps its secret (#1049)", async () => {
    const server = fakeSecurity({ service: { ...POCKET_ID, direct: true } });
    show("service");
    fireEvent.click(
      await screen.findByRole("button", { name: "Change Pocket ID" }),
    );
    expect(
      screen.getByRole("heading", { name: "Change Pocket ID" }),
    ).toBeVisible();
    expect(await screen.findByLabelText("Address")).toHaveValue(
      "https://id.example.org",
    );
    expect(screen.getByLabelText("Client ID")).toHaveValue("hatchdoor");
    expect(screen.getByLabelText("Client secret")).toHaveValue("");
    expect(
      screen.getByText("Leave it empty to keep the one you have."),
    ).toBeVisible();
    type("Name", "Home login");
    // The same one, however it is typed.
    type("Address", "https://id.example.org/");
    press("Remove mfa");
    type(CODE, RIGHT_CODE);
    press("Save");
    expect(await screen.findByText("Saved.")).toBeVisible();
    expect(server.sent).toEqual([
      [
        CHANGE,
        {
          current_address: POCKET_ID.address,
          name: "Home login",
          address: "https://id.example.org/",
          client_id: "hatchdoor",
          client_secret: "",
          strong_words: ["phr", "phrh"],
          proof: RIGHT_CODE,
        },
      ],
    ]);
    expect(lineOf("Home login")).toBeVisible();
  });

  it("says who is back after a move to an earlier service (#1049)", async () => {
    const server = fakeSecurity({ service: POCKET_ID });
    server.usersThere = 2;
    // Among them the reader, who has nothing else and whose account waited.
    const me = {
      password: null,
      tie: { service: "Pocket ID", account: "nora", waiting: true },
    };
    server.me = me;
    server.meAfter = { ...me, tie: { ...me.tie, waiting: false } };
    show("change-service");
    await screen.findByLabelText(CODE);
    type("Address", "https://sso.example.org");
    type("Client secret", "another secret");
    press("Save");
    expect(screen.getByRole("dialog")).toHaveTextContent(
      "An account that somebody connected at that address before works again.",
    );
    type(CODE, RIGHT_CODE);
    answer("Change the service");
    expect(
      await screen.findByText(
        "Saved. 2 people use it again. Everyone else connects their account on their own page.",
      ),
    ).toBeVisible();
  });

  it("asks before a move to another address, and says whose only way in it is (#1049)", async () => {
    const server = fakeSecurity({
      service: { ...POCKET_ID, only_way_in: ["wim", "lotte"] },
    });
    show("change-service");
    await screen.findByLabelText(CODE);
    type("Address", "https://sso.example.org/");
    // The question asks for the code instead.
    expect(screen.queryByLabelText(CODE)).toBeNull();
    press("Save");
    expect(screen.getByRole("alert")).toHaveTextContent(
      "Type the client secret the service shows for Hatchdoor.",
    );
    type("Client secret", "another secret");
    press("Save");
    const dialog = screen.getByRole("dialog", {
      name: "Move to https://sso.example.org?",
    });
    expect(dialog).toHaveTextContent(
      "Hatchdoor sees another address as another service, so everyone has to connect again, on their own page.",
    );
    expect(dialog).toHaveTextContent(
      "wim and lotte have no password, so Pocket ID is their only way in. Make each of them a reset link afterwards, under People and groups.",
    );
    expect(
      inDialog().getByRole("checkbox", {
        name: /Sign out the devices that came in through Pocket ID/,
      }),
    ).toBeChecked();
    type(CODE, RIGHT_CODE);

    // What is wrong with the address is there still once the question closes.
    server.serviceRefusal = { field: "address", error: "Nothing answered." };
    answer("Change the service");
    expect(await inDialog().findByText("Nothing answered.")).toBeVisible();
    answer("Cancel");
    expect(screen.getByRole("alert")).toHaveTextContent("Nothing answered.");
    server.serviceRefusal = null;
    press("Save");
    answer("Change the service");
    expect(
      await screen.findByText(
        "Saved. Everyone connects Pocket ID again on their own page.",
      ),
    ).toBeVisible();
    expect(server.sent.at(-1)?.[1]).toMatchObject({
      address: "https://sso.example.org/",
      client_secret: "another secret",
      sign_out: true,
    });
  });

  it("disconnects one, and leaves people signed in without the tick (#1049)", async () => {
    const server = fakeSecurity({
      service: { ...POCKET_ID, only_way_in: ["wim"] },
    });
    show("service");
    const button = { name: "Disconnect Pocket ID" };
    fireEvent.click(await screen.findByRole("button", button));
    const dialog = screen.getByRole("dialog", {
      name: "Disconnect Pocket ID?",
    });
    expect(dialog).toHaveTextContent(
      "Nobody can sign in through it any more. If you connect the same service again later, everyone's account works again.",
    );
    expect(dialog).toHaveTextContent(
      "wim has no password, so Pocket ID is their only way in. Make them a reset link afterwards, under People and groups.",
    );
    fireEvent.click(inDialog().getByRole("checkbox"));
    type(CODE, RIGHT_CODE);
    answer("Disconnect");
    expect(await screen.findByText("Pocket ID is disconnected.")).toBeVisible();
    expect(screen.getByText("None connected")).toBeVisible();
    expect(server.sent).toEqual([
      [
        `${CHANGE}/disconnect`,
        {
          current_address: POCKET_ID.address,
          sign_out: false,
          proof: RIGHT_CODE,
        },
      ],
    ]);
  });

  it("keeps the one that is the reader's own only way in (#1049)", async () => {
    const server = fakeSecurity({
      service: { ...POCKET_ID, only_way_in: ["nora", "wim"] },
      me: {
        password: null,
        tie: { service: "Pocket ID", account: "nora", waiting: false },
      },
    });
    show("service");
    const refused = () => {
      const dialog = screen.getByRole("dialog");
      expect(dialog).toHaveTextContent(
        "Pocket ID is your own only way in. Choose a password first, on your own page.",
      );
      // The others are named all the same.
      expect(dialog).toHaveTextContent(
        "wim has no password, so Pocket ID is their only way in.",
      );
      expect(inDialog().getAllByRole("button")).toHaveLength(1);
      answer("Close");
      expect(screen.queryByRole("dialog")).toBeNull();
    };
    fireEvent.click(
      await screen.findByRole("button", { name: "Disconnect Pocket ID" }),
    );
    // The reader's own page can come after the button.
    await inDialog().findByRole("button", { name: "Close" });
    refused();
    press("Change Pocket ID");
    type("Address", "https://sso.example.org");
    type("Client secret", "another secret");
    press("Save");
    refused();
    expect(server.sent).toEqual([]);
  });

  it("only tells whether people go straight there when the server decides (#1048)", async () => {
    fakeSecurity({
      service: { ...POCKET_ID, set_on_server: true, direct: true },
    });
    show("service");
    const plaque = (await screen.findByText("Set on the server")).parentElement;
    expect(plaque).toHaveTextContent(
      "Go straight to Pocket IDyes, and the password box is at /sign-in",
    );
    expect(screen.queryByRole("button", { name: /Go straight/ })).toBeNull();
  });

  it("warns when it is all that lets the admins in", async () => {
    fakeSecurity({ service: POCKET_ID, an_admin_has_a_password: false });
    show();
    expect((await checks())[0]).toBe("Only Pocket ID lets the admins in");
    press(/Only Pocket ID/);
    expect(
      screen.getByText(/No admin here has a password\./),
    ).toHaveTextContent("the only way back in is the command on the server");
    expect(lineOf("Pocket ID")).toHaveTextContent("4 people use it");
  });

  it("is among what changed, by whom", async () => {
    const event = { service: "Pocket ID", is_new: true } as const;
    fakeSecurity({
      service: POCKET_ID,
      events: [
        {
          ...event,
          at: "2026-12-29T10:00:00Z",
          what: "service_connected",
          by: "nora",
        },
        { ...event, at: "2026-12-28T10:00:00Z", what: "service_changed" },
        {
          ...event,
          at: "2026-12-27T10:00:00Z",
          what: "service_changed",
          by: "ines",
        },
        {
          ...event,
          at: "2026-12-26T10:00:00Z",
          what: "service_disconnected",
          by: "ines",
        },
        {
          ...event,
          at: "2026-12-25T10:00:00Z",
          what: "account_removed",
          by: "ines",
          person: "tomas",
        },
      ],
    });
    show("lately");
    expect(
      await screen.findByText(
        "ines changed Pocket ID, the outside sign-in service.",
      ),
    ).toBeVisible();
    expect(
      screen.getByText(
        "ines disconnected Pocket ID, the outside sign-in service.",
      ),
    ).toBeVisible();
    expect(
      screen.getByText("ines removed Pocket ID from tomas."),
    ).toBeVisible();
    expect(
      await screen.findByText(
        "nora connected Pocket ID, an outside sign-in service.",
      ),
    ).toBeVisible();
    expect(
      screen.getByText(
        "The server's settings file changed the outside sign-in service, Pocket ID.",
      ),
    ).toBeVisible();
  });
});

describe("an admin with the outside service only (#1048)", () => {
  const ALONE = {
    password: null,
    authenticator: null,
    tie: { service: "Pocket ID", account: "nora", waiting: false },
    sign_in_service: "Pocket ID",
  };
  const PROVED = "2026-12-30T10:15:00Z";

  /** The report is there before the reader's own page is. */
  function showBeforeOwnPage(open: string) {
    const answer = vi.mocked(globalThis.fetch).getMockImplementation()!;
    let goOn = () => {};
    const held = new Promise<void>((done) => (goOn = done));
    vi.mocked(globalThis.fetch).mockImplementation(async (input, init) => {
      if (String(input) === "/api/v1/me") {
        await held;
      }
      return answer(input, init);
    });
    show(open);
    return goOn;
  }

  it.each([
    ["proxy", "Name your proxy", "Address of the proxy"],
    ["connect-service", "Connect a sign-in service", "Address"],
  ])(
    "comes back to the %s form without another question",
    async (open, title, field) => {
      const server = fakeSecurity({ me: { ...ALONE, proved_until: PROVED } });
      server.provedUntil = PROVED;
      const goOn = showBeforeOwnPage(open);
      expect(await screen.findByRole("heading", { name: title })).toBeVisible();
      goOn();
      expect(await screen.findByLabelText(field)).toBeVisible();
      expect(screen.queryByRole("dialog")).toBeNull();
      expect(screen.queryByText(/first checks that it's you/)).toBeNull();
    },
  );

  it("is asked at once where nothing was proved", async () => {
    fakeSecurity({ me: ALONE });
    show("proxy");
    expect(await screen.findByRole("dialog")).toHaveTextContent(
      "Sign in at Pocket ID once more",
    );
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

describe("after an update from 2.x (#1051)", () => {
  it("tells of the token agents share, and leads to whoever has it", async () => {
    const token = { ends_at: "2027-01-22T10:00:00Z", yours: true };
    fakeSecurity({ token_from_2x: token });
    show();
    expect((await checks())[0]).toBe("Agents still share the token from 2.x");
    expect(
      screen.getByText(
        "It stops on 22 January 2027. Give each agent its own key before then.",
      ),
    ).toBeVisible();
    press(/Agents still share/);
    expect(screen.getByTestId("address")).toHaveTextContent(
      "?page=you&open=keys",
    );
    cleanup();
    vi.restoreAllMocks();

    fakeSecurity({ token_from_2x: { ...token, yours: false } });
    show();
    await checks();
    press(/Agents still share/);
    expect(screen.getByTestId("address")).toHaveTextContent("?page=agents");
  });

  it("tells of a missing place for home folders, and what line adds it", async () => {
    fakeSecurity({
      home_folders: {
        ready: false,
        to_add: { volume: "- ./people:/data/people" },
      },
    });
    show();
    expect((await checks())[0]).toBe("There is no place for home folders yet");
    expect(
      screen.getByText(
        "Only admins can add Vaults, and no Vault can be given away.",
      ),
    ).toBeVisible();
    press(/There is no place/);
    expect(
      await screen.findByRole("heading", { name: "A place for home folders" }),
    ).toBeVisible();
    expect(screen.getByText("- ./people:/data/people")).toBeVisible();
    cleanup();
    vi.restoreAllMocks();

    // Once it is there, the old address of that page is the list.
    fakeSecurity();
    show("folder");
    expect(await screen.findByText("Everything is in order.")).toBeVisible();
  });
});
