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

import { loadOwnPage, type Notice } from "./ownPage";
import {
  aKey,
  fakeOwnPage,
  HERE,
  RIGHT_CODE,
  RIGHT_PASSWORD,
  stopTheClock,
} from "../../test/ownPageServer";
import { SinceLastVisit } from "./SinceLastVisit";
import { YourSignIn } from "./YourSignIn";

beforeEach(() => {
  stopTheClock();
});

afterEach(() => {
  cleanup();
  vi.useRealTimers();
  vi.restoreAllMocks();
});

const notice = (over: Partial<Notice> = {}): Notice => ({
  id: "n1",
  what: "new_device",
  device_id: "chrome",
  at: "2026-12-28T10:00:00Z",
  device: "Chrome on Windows",
  address: "203.0.113.40",
  place: "outside",
  by: null,
  ...over,
});

/** The dialog over the app, with the page it sends people to beneath it. */
function App() {
  const { pathname } = useLocation();
  return (
    <>
      {pathname === "/settings" ? <YourSignIn /> : <p>A note</p>}
      <SinceLastVisit>
        <p>What is new</p>
      </SinceLastVisit>
    </>
  );
}
const show = () =>
  render(
    <MemoryRouter initialEntries={["/"]}>
      <App />
    </MemoryRouter>,
  );
const press = (name: string) =>
  fireEvent.click(screen.getByRole("button", { name }));
const type = (label: string, value: string) =>
  fireEvent.change(screen.getByLabelText(label), { target: { value } });

/** Another dialog of the app. */
function openDialog() {
  const other = document.createElement("div");
  other.setAttribute("aria-modal", "true");
  document.body.append(other);
  return other;
}
/** Until everything under way is drawn, however busy the machine is. */
const aMoment = () =>
  act(async () => {
    await new Promise((done) => setTimeout(done, 50));
  });

it("says nothing when nothing happened, and lets What's new through", async () => {
  fakeOwnPage();
  show();
  expect(await screen.findByText("What is new")).toBeVisible();
  expect(screen.queryByRole("dialog")).toBeNull();
});

it("lets What's new through when the page cannot be read", async () => {
  vi.spyOn(globalThis, "fetch").mockRejectedValue(new TypeError("away"));
  show();
  expect(await screen.findByText("What is new")).toBeVisible();

  // It asks as soon as a read works, and What's new is read.
  const whatIsNew = openDialog();
  vi.restoreAllMocks();
  fakeOwnPage({ notices: [notice()] });
  await act(async () => {
    await loadOwnPage();
  });
  await aMoment();
  expect(screen.getByText("What is new")).toBeVisible();
  whatIsNew.remove();
  expect(await screen.findByText("Since you were last here")).toBeVisible();
});

it("tells what happened, once, before What's new", async () => {
  const server = fakeOwnPage({
    notices: [
      notice(),
      notice({ id: "n2", what: "password_changed" }),
      notice({
        id: "n3",
        what: "authenticator_replaced",
        at: "2026-12-29T10:00:00Z",
        device_id: "other",
        device: null,
        address: "198.51.100.7",
      }),
    ],
  });
  show();
  const dialog = await screen.findByRole("dialog", {
    name: "Since you were last here",
  });
  expect(dialog).toHaveTextContent(
    "A new device signed in as you on 28 December: Chrome on Windows, from outside your home (203.0.113.40).",
  );
  expect(dialog).toHaveTextContent(
    "Your password was changed there the same day.",
  );
  expect(dialog).toHaveTextContent(
    "Your codes were moved to another phone on 29 December, on an unknown device (198.51.100.7).",
  );
  expect(screen.queryByText("What is new")).toBeNull();
  // It can open while somebody types: no button has the focus, and Escape
  // answers nothing.
  await waitFor(() =>
    expect(within(dialog).getByRole("heading")).toHaveFocus(),
  );
  fireEvent.keyDown(document, { key: "Escape" });
  expect(screen.getByRole("dialog")).toBeVisible();
  // Back from the heading stays inside too.
  fireEvent.keyDown(document, { key: "Tab", shiftKey: true });
  expect(dialog).toContainElement(document.activeElement as HTMLElement);
  expect(within(dialog).getByRole("heading")).not.toHaveFocus();

  press("That was me");
  expect(await screen.findByText("What is new")).toBeVisible();
  expect(server.sent).toEqual([
    ["notices/settle", { ids: ["n1", "n2", "n3"], mine: true }],
  ]);
});

it("names the admin or the server behind a way back in", async () => {
  fakeOwnPage({
    notices: [
      notice({ what: "password_reset", by: "nora" }),
      notice({ id: "n2", what: "password_reset_from_server" }),
      notice({
        id: "n3",
        what: "authenticator_removed",
        by: "ines",
        device_id: "none",
        device: null,
        address: null,
        place: null,
      }),
      notice({
        id: "n4",
        what: "tie_removed",
        service: "Pocket ID",
        by: "ines",
        device_id: "none",
        device: null,
        address: null,
        place: null,
      }),
    ],
  });
  show();
  const dialog = await screen.findByRole("dialog");
  for (const line of [
    "ines removed your account at Pocket ID on 28 December. If you asked for that, it was you.",
    "Your password was changed with a reset link from nora on 28 December, on Chrome on Windows (203.0.113.40).",
    "Your password was changed with a reset link made on the server there the same day.",
    "ines removed your authenticator code on 28 December. If you asked for that, it was you.",
  ]) {
    expect(dialog).toHaveTextContent(line);
  }
});

it.each([
  [["nora", "ines"], "ask nora or ines to remove your authenticator code"],
  [[], "run the command on the server that prints a reset link"],
])(
  "names the way back in for someone whose codes went elsewhere, with %j to ask",
  async (other_admins, way) => {
    fakeOwnPage({
      notices: [notice({ what: "authenticator_replaced" })],
      other_admins,
    });
    show();
    fireEvent.click(
      await screen.findByRole("button", { name: "That wasn't me" }),
    );
    const steps = screen.getByRole("dialog", { name: "Shut them out" });
    expect(steps).toHaveTextContent(way);
    expect(steps).not.toHaveTextContent("Tell an admin too");
  },
);

it("says nothing about lost codes to someone who signed in after they moved", async () => {
  fakeOwnPage({
    notices: [
      notice({ what: "authenticator_replaced", at: "2026-12-01T10:00:00Z" }),
    ],
  });
  show();
  fireEvent.click(
    await screen.findByRole("button", { name: "That wasn't me" }),
  );
  const steps = screen.getByRole("dialog", { name: "Shut them out" });
  expect(steps).toHaveTextContent("Sign out everywhere else");
  expect(steps).not.toHaveTextContent("no longer gives the code");
});

it("walks somebody who did not do it through shutting the other out", async () => {
  const server = fakeOwnPage({
    notices: [notice()],
    admin: false,
    other_admins: ["nora"],
  });
  show();
  fireEvent.click(
    await screen.findByRole("button", { name: "That wasn't me" }),
  );
  let steps = screen.getByRole("dialog", { name: "Shut them out" });
  expect(steps).toHaveTextContent("Tell an admin too: nora.");

  // One: everywhere else.
  press("Sign out everywhere else");
  type("The code from your phone", RIGHT_CODE);
  fireEvent.click(
    within(screen.getByRole("dialog")).getByRole("button", {
      name: "Sign out everywhere else",
    }),
  );
  steps = await screen.findByRole("dialog", { name: "Shut them out" });
  expect(steps).toHaveTextContent("Done. Only this device is signed in.");

  // What it did stays on the page under the dialog.
  expect(
    screen.getByText("You are signed out everywhere except here."),
  ).toBeInTheDocument();

  // Two: the password, on its own page, and back here after it. Leaving that
  // page undone comes back too.
  press("Change password");
  expect(screen.queryByRole("dialog")).toBeNull();
  press("Cancel");
  await screen.findByRole("dialog", { name: "Shut them out" });
  press("Change password");
  type("Current password", RIGHT_PASSWORD);
  type("New password", "a few words in a row");
  press("Change password");
  steps = await screen.findByRole("dialog", { name: "Shut them out" });
  expect(within(steps).queryByRole("button", { name: "Change password" })).toBe(
    null,
  );

  // Not settled until the end, so closing the browser half way asks again.
  expect(server.page.notices).toHaveLength(1);
  press("Done");
  await waitFor(() => expect(server.page.notices).toEqual([]));
  // Not the person's doing, so the device is not made one of theirs.
  expect(server.sent.at(-1)).toEqual([
    "notices/settle",
    { ids: ["n1"], mine: false },
  ]);
  expect(await screen.findByText("What is new")).toBeVisible();
});

it("tells of a change to an agent key, and ends on a look at the keys", async () => {
  const server = fakeOwnPage({
    notices: [
      notice(),
      notice({
        id: "n2",
        what: "key_made",
        key: {
          id: "key-1",
          name: "Garden robot",
          level: "read_write",
          vaults: "every",
        },
      }),
    ],
    agent_keys: [aKey({ name: "Garden robot" })],
    sign_ins: [HERE],
  });
  show();
  expect(await screen.findByRole("dialog")).toHaveTextContent(
    "An agent key called Garden robot was made there. It can read and write in every Vault you can reach.",
  );
  press("That wasn't me");
  expect(screen.getByRole("dialog")).toHaveTextContent(
    "Cancel each one you didn't make. Signing out does not stop them.",
  );
  press("Show my keys");
  // The keys are looked at on their own page, and this waits meanwhile.
  expect(
    await screen.findByRole("heading", { name: "Agent keys" }),
  ).toBeVisible();
  expect(screen.queryByRole("dialog")).toBeNull();
  press("‹ Your sign-in and agent keys");
  const steps = await screen.findByRole("dialog", { name: "Shut them out" });
  expect(
    within(steps).getByText("Look at your agent keys").closest("li"),
  ).toHaveAttribute("data-done", "true");
  expect(server.page.notices).toHaveLength(2);
});

it("tells of an account at the outside service, and takes it off with the rest (#1047)", async () => {
  const server = fakeOwnPage({
    sign_in_service: "Pocket ID",
    tie: { service: "Pocket ID", account: "mallory", waiting: false },
    notices: [notice({ what: "tie_made", service: "Pocket ID" })],
  });
  show();
  const dialog = await screen.findByRole("dialog");
  expect(dialog).toHaveTextContent(
    "An account at Pocket ID was connected to your sign-in on 28 December, on Chrome on Windows",
  );
  press("That wasn't me");
  const step = (await screen.findByText("Remove the Pocket ID account"))
    .parentElement!;
  expect(step).toHaveTextContent(
    "Pocket ID: mallory. It lets its owner in without your password.",
  );
  fireEvent.click(within(step).getByRole("button", { name: "Remove it" }));
  type("The code from your phone", RIGHT_CODE);
  press("Remove it");
  expect(
    await screen.findByText("Done. No account there lets anyone in as you."),
  ).toBeVisible();
  expect(server.page.tie).toBeNull();
});

it("tells of an account at the outside service that was removed (#1047)", async () => {
  fakeOwnPage({
    notices: [notice({ what: "tie_removed", service: "Pocket ID" })],
  });
  show();
  expect(await screen.findByRole("dialog")).toHaveTextContent(
    "Your account at Pocket ID was removed from your sign-in on 28 December",
  );
});

it("names the admin who made a key, and asks for no steps", async () => {
  const server = fakeOwnPage({
    notices: [
      notice({
        what: "key_made",
        by: "nora",
        key: { id: "k", name: "Codex", level: "read", vaults: "every" },
      }),
      notice({
        id: "n2",
        what: "key_cancelled",
        by: "nora",
        key: { id: "o", name: "Old one", level: "read", vaults: "every" },
      }),
    ],
    agent_keys: [aKey({ name: "Codex" })],
  });
  show();
  const dialog = await screen.findByRole("dialog");
  expect(dialog).toHaveTextContent(
    "nora made an agent key for you on 28 December: Codex. It can read every Vault you can reach.",
  );
  expect(dialog).toHaveTextContent(
    "nora cancelled your agent key Old one on 28 December.",
  );
  expect(within(dialog).queryByText("That wasn't me")).toBeNull();
  press("See my keys");
  expect(
    await screen.findByRole("heading", { name: "Agent keys" }),
  ).toBeVisible();
  await waitFor(() => expect(server.page.notices).toEqual([]));
});

it("names the reader's own agent that did something to their keys", async () => {
  const byAgent = (over: Partial<Notice>, name: string) =>
    notice({
      by: "robin",
      by_agent: "Claude Code",
      key: { id: name, name, level: "read", vaults: "every" },
      ...over,
    });
  const server = fakeOwnPage({
    notices: [
      byAgent({ what: "key_made" }, "Codex"),
      byAgent({ id: "n2", what: "key_changed" }, "Laptop"),
      byAgent({ id: "n3", what: "key_cancelled" }, "Old one"),
    ],
  });
  show();
  const dialog = await screen.findByRole("dialog");
  for (const line of [
    "Your agent Claude Code made an agent key for you on 28 December: Codex. It can read every Vault you can reach.",
    "Your agent Claude Code changed your agent key Laptop on 28 December. It can read every Vault you can reach.",
    "Your agent Claude Code cancelled your agent key Old one on 28 December.",
  ]) {
    expect(dialog).toHaveTextContent(line);
  }
  expect(dialog).not.toHaveTextContent("robin");
  expect(within(dialog).queryByText("That wasn't me")).toBeNull();
  press("Fine");
  await waitFor(() => expect(server.page.notices).toEqual([]));
});

it("closes however many keys an agent made", async () => {
  const server = fakeOwnPage({
    notices: Array.from({ length: 450 }, (_, number) =>
      notice({
        id: `n${number}`,
        what: "key_made",
        by: "robin",
        by_agent: "Claude Code",
        key: {
          id: `k${number}`,
          name: "Codex",
          level: "read",
          vaults: "every",
        },
      }),
    ),
  });
  show();
  await screen.findByRole("dialog");
  press("Fine");
  await waitFor(() => expect(server.page.notices).toEqual([]));
  const sent = server.sent
    .filter(([route]) => route === "notices/settle")
    .map(([, body]) => (body as { ids: string[] }).ids.length);
  expect(sent).toEqual([200, 200, 50]);
  expect(await screen.findByText("What is new")).toBeVisible();
});

it.each([
  [
    "manage",
    "It can read and write in every Vault you can reach, and manage the ones you own.",
  ],
  [
    "admin",
    "It can read and write in every Vault you can reach, and do an admin's work.",
  ],
] as const)("says what more a key can do, %s", async (level, words) => {
  fakeOwnPage({
    notices: [
      notice({
        what: "key_made",
        key: { id: "k", name: "House keeper", level, vaults: "every" },
      }),
    ],
  });
  show();
  expect(await screen.findByRole("dialog")).toHaveTextContent(words);
});

it("tells two devices of one kind and address apart", async () => {
  fakeOwnPage({
    notices: [
      notice(),
      notice({ id: "n2", what: "password_changed", device_id: "other" }),
    ],
  });
  show();
  expect(await screen.findByRole("dialog")).toHaveTextContent(
    "Your password was changed on 28 December, on Chrome on Windows (203.0.113.40).",
  );
});

it.each(["at the first look", "when the app is brought back"])(
  "waits for another dialog to be answered, %s",
  async (when) => {
    const server = fakeOwnPage();
    let other: HTMLElement;
    if (when === "at the first look") {
      server.page = { ...server.page, notices: [notice()] };
      other = openDialog();
      show();
    } else {
      show();
      await screen.findByText("What is new");
      server.page = { ...server.page, notices: [notice()] };
      other = openDialog();
      document.dispatchEvent(new Event("visibilitychange"));
    }
    await aMoment();
    expect(screen.queryByText("Since you were last here")).toBeNull();
    other.remove();
    expect(await screen.findByText("Since you were last here")).toBeVisible();
  },
);

it("does not wait for a closed sheet of the top bar", async () => {
  fakeOwnPage({ notices: [notice()] });
  const sheet = openDialog();
  sheet.setAttribute("aria-hidden", "true");
  show();
  expect(await screen.findByText("Since you were last here")).toBeVisible();
  sheet.remove();
});

it("keeps what comes in with a change here for the next visit", async () => {
  const server = fakeOwnPage();
  show();
  await screen.findByText("What is new");
  server.page = { ...server.page, notices: [notice()] };
  await act(async () => {
    await loadOwnPage();
  });
  await aMoment();
  expect(screen.queryByText("Since you were last here")).toBeNull();
  expect(screen.getByText("What is new")).toBeVisible();
});

it("looks again when the app is brought back", async () => {
  const server = fakeOwnPage();
  show();
  await screen.findByText("What is new");
  server.page = { ...server.page, notices: [notice()] };
  document.dispatchEvent(new Event("visibilitychange"));
  expect(await screen.findByRole("dialog")).toBeVisible();
});

it("leaves room for taking off a password the reader doesn't know", async () => {
  fakeOwnPage({
    notices: [notice({ what: "password_added" })],
    authenticator: null,
    code_needed: false,
    sign_in_service: "Pocket ID",
    tie: { service: "Pocket ID", account: "lotte", waiting: false },
    proved_until: "2026-12-30T10:15:00Z",
  });
  show();
  fireEvent.click(
    await screen.findByRole("button", { name: "That wasn't me" }),
  );
  press("Change password");
  press("remove it");
  // `getByRole` fails on two of them.
  expect(screen.getByRole("dialog")).toHaveTextContent("Remove your password?");
  press("Remove password");
  const steps = await screen.findByRole("dialog", { name: "Shut them out" });
  expect(steps).toHaveTextContent("Someone may get in at Pocket ID as you");
  expect(steps).not.toHaveTextContent("Change your password");
});

it("has a password chosen before the only way in goes", async () => {
  fakeOwnPage({
    notices: [notice({ what: "tie_made", service: "Pocket ID" })],
    password: null,
    authenticator: null,
    sign_in_service: "Pocket ID",
    tie: { service: "Pocket ID", account: "lotte", waiting: false },
    proved_until: "2026-12-30T10:15:00Z",
  });
  show();
  fireEvent.click(
    await screen.findByRole("button", { name: "That wasn't me" }),
  );
  expect(screen.getByRole("dialog")).toHaveTextContent(
    "It is your only way in, so choose a password first.",
  );
  press("Choose a password");
  expect(screen.queryByRole("dialog")).toBeNull();
  expect(screen.getByLabelText("Password")).toBeVisible();
});

it("tells the first admin that the agents of 2.x need a key, before the rest (#1051)", async () => {
  const ofToken = notice({
    id: "n2",
    what: "key_from_2x",
    device: null,
    address: null,
    key: {
      id: "key-2x",
      name: "Shared token from 2.x",
      level: "manage",
      vaults: "every",
      ends_at: "2027-01-22T10:00:00Z",
    },
  });
  const server = fakeOwnPage({ notices: [notice(), ofToken] });
  show();
  const dialog = await screen.findByRole("dialog", {
    name: "Your agents need a new key",
  });
  expect(dialog).toHaveTextContent(
    "Your agents still share the one token from 2.x. It stops on 22 January 2027. Before then, make each agent a key of its own.",
  );
  press("Later");
  const rest = await screen.findByRole("dialog", {
    name: "Since you were last here",
  });
  expect(server.sent).toEqual([
    ["notices/settle", { ids: ["n2"], mine: true }],
  ]);
  expect(rest).not.toHaveTextContent("2.x");
  cleanup();
  vi.restoreAllMocks();

  fakeOwnPage({ notices: [ofToken] });
  show();
  await screen.findByRole("dialog");
  press("Go to my keys");
  expect(
    await screen.findByRole("heading", { name: "Agent keys" }),
  ).toBeVisible();
  expect(screen.queryByRole("dialog")).toBeNull();
});

describe("a server that was a public demo (#1053)", () => {
  const wasPublic = (
    over: Partial<NonNullable<Notice["public_demo"]>> = {},
    id = "d1",
  ) =>
    notice({
      id,
      what: "public_demo",
      device: null,
      address: null,
      place: null,
      public_demo: {
        // Of this test's own clock, as the page shows a reader theirs.
        from: new Date(2026, 11, 20, 9, 12).toISOString(),
        to: new Date(2026, 11, 29, 22, 40).toISOString(),
        person: "nora",
        vaults: null,
        ...over,
      },
    });
  const dialog = () =>
    screen.findByRole("dialog", { name: "Since you were last here" });

  it("tells from when to when, and as whom visitors looked around", async () => {
    const server = fakeOwnPage({ notices: [wasPublic()] });
    show();
    expect(await dialog()).toHaveTextContent(
      "This server was a public demo from 20 December, 09:12 to 29 December, 22:40.Anyone with the address could look around as nora, without signing in. Nobody could change anything.",
    );
    expect(screen.queryByText(/Didn't expect this/)).toBeNull();
    press("Fine");
    expect(await screen.findByText("What is new")).toBeVisible();
    expect(server.sent).toEqual([
      ["notices/settle", { ids: ["d1"], mine: true }],
    ]);
  });

  it("says that the notes of all Vaults were open when nobody was picked", async () => {
    fakeOwnPage({
      notices: [
        wasPublic({
          from: new Date(2026, 11, 29, 21, 55).toISOString(),
          person: null,
          vaults: 7,
        }),
      ],
    });
    show();
    expect(await dialog()).toHaveTextContent(
      "This server was a public demo on 29 December, from 21:55 to 22:40.Nobody was picked to look around as, so anyone with the address could read the notes in all 7 Vaults. Nobody could change anything.Didn't expect this? The switch is in the setup file on the server, so someone who can reach that file turned it on.",
    );
  });

  it("comes before news that asks whether it was the reader", async () => {
    fakeOwnPage({
      notices: [notice(), wasPublic(), wasPublic({ person: "tomas" }, "d2")],
    });
    show();
    expect(await dialog()).toHaveTextContent(/as nora.*as tomas/);
    expect(screen.queryByRole("button", { name: "That was me" })).toBeNull();
    press("Fine");
    expect(
      await screen.findByRole("button", { name: "That was me" }),
    ).toBeVisible();
  });
});
