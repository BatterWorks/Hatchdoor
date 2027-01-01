import {
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
  within,
} from "@testing-library/react";
import { MemoryRouter, useLocation } from "react-router-dom";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { aKey, stopTheClock } from "../../test/ownPageServer";
import {
  fakePeople,
  INES,
  NORA,
  RIGHT_CODE,
  TOMAS,
} from "../../test/peopleServer";
import { lastSignedInAs } from "../signing-in/signInApi";
import { PeopleAndGroups } from "./PeopleAndGroups";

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

/** The page in one router, which the reader can leave. */
const Elsewhere = ({ isIn }: { isIn: boolean }) => (
  <MemoryRouter initialEntries={["/settings?page=people"]}>
    {isIn ? <PeopleAndGroups /> : null}
    <Address />
  </MemoryRouter>
);

const show = (address = "?page=people") =>
  render(
    <MemoryRouter initialEntries={[`/settings${address}`]}>
      <PeopleAndGroups />
      <Address />
    </MemoryRouter>,
  );
const showPerson = async (name: string) => {
  show(`?page=people&person=id-${name}`);
  await screen.findByRole("heading", { name: new RegExp(`^${name}`) });
};
const press = (name: string | RegExp) =>
  fireEvent.click(screen.getByRole("button", { name }));
const type = (label: string, value: string) =>
  fireEvent.change(screen.getByLabelText(label), { target: { value } });
const inDialog = () => within(screen.getByRole("dialog"));
const answer = (name: string) =>
  fireEvent.click(inDialog().getByRole("button", { name }));
const lineOf = (name: string) =>
  screen.getByText(name).closest(".settings-line");
const CODE = "The code from your phone";

describe("the list", () => {
  it("shows an admin who is here and how far each invite is", async () => {
    fakePeople();
    show();
    expect(await screen.findByText("nora (you)")).toBeVisible();
    expect(lineOf("nora (you)")).toHaveTextContent(
      "Signs in with a password and an authenticator codeadmin",
    );
    expect(lineOf("lotte")).toHaveTextContent(
      "Has not used the invite link yet. It runs out in 5 daysinvited",
    );
    expect(lineOf("bram")).toHaveTextContent(
      "The invite link ran out before it was usedran out",
    );

    press("tomas");
    expect(screen.getByTestId("address")).toHaveTextContent(
      "?page=people&person=id-tomas",
    );
    press("‹ People and groups");
    expect(screen.getByRole("button", { name: "Add a person" })).toBeVisible();
  });

  it("gives someone who is no admin the names and nothing to change", async () => {
    fakePeople([
      { ...NORA, you: false, signs_in_with: undefined },
      { ...TOMAS, you: true, signs_in_with: undefined },
    ]);
    show();
    expect(await screen.findByText("tomas (you)")).toBeVisible();
    expect(screen.getByText("nora")).toBeVisible();
    expect(
      screen.getByText("Who is on this server. Admins add and remove people."),
    ).toBeVisible();
    expect(
      screen.getAllByRole("button").map((button) => button.textContent),
    ).toEqual(["Who can open what", "nora", "tomas (you)"]);
    press("nora");
    expect(screen.getByRole("heading", { name: "nora" })).toBeVisible();
    expect(
      screen.getAllByRole("button").map((button) => button.textContent),
    ).toEqual(["‹ People and groups"]);
  });

  it("tells an admin of a shared server what HTTPS adds, and nobody else", async () => {
    const isNoted = () =>
      screen.queryByText(/Connections to this server aren't encrypted/) !==
      null;
    fakePeople();
    show();
    await screen.findByText("nora (you)");
    expect(isNoted()).toBe(true);
    cleanup();
    fakePeople([NORA]);
    show();
    await screen.findByText("nora (you)");
    expect(isNoted()).toBe(false);
    cleanup();
    fakePeople([
      { ...NORA, you: false },
      { ...TOMAS, you: true },
    ]);
    show();
    await screen.findByText("tomas (you)");
    expect(isNoted()).toBe(false);
  });

  it("says that it cannot be read, and reads it again", async () => {
    const server = fakePeople();
    server.isAway = true;
    show();
    expect(await screen.findByRole("alert")).toHaveTextContent(
      "Could not read who is on this server.",
    );
    server.isAway = false;
    press("Try again");
    expect(await screen.findByText("nora (you)")).toBeVisible();
  });
});

describe("adding a person", () => {
  it("shows the link once, on the page of the new person", async () => {
    const server = fakePeople([NORA]);
    show();
    await screen.findByText("nora (you)");
    press("Add a person");
    answer("Add and make a link");
    expect(screen.getByRole("alert")).toHaveTextContent("Type a sign-in name.");
    expect(server.sent).toEqual([]);

    type("Sign-in name", " greet ");
    answer("Add and make a link");
    expect(
      await screen.findByRole("heading", { name: "Invite link for greet" }),
    ).toBeVisible();
    expect(server.sent).toEqual([
      ["POST", "", { sign_in_name: "greet", group_ids: [] }],
    ]);
    const link = `${window.location.origin}/invite#fresh`;
    expect(screen.getByText(link)).toBeVisible();
    // It is gone once closed, so only its button closes it.
    fireEvent.keyDown(document, { key: "Escape" });
    expect(screen.getByText(link)).toBeVisible();

    answer("Done");
    expect(screen.queryByText(link)).toBeNull();
    expect(screen.getByTestId("address")).toHaveTextContent("person=id-new");
    expect(
      screen.getByText(/greet has not used the invite link yet/),
    ).toHaveTextContent("It runs out in 7 days.");
    // They have nothing to sign in with yet.
    expect(screen.queryByRole("button", { name: "Admin" })).toBeNull();
  });

  it("puts the name in small letters", async () => {
    const server = fakePeople([NORA]);
    show();
    await screen.findByText("nora (you)");
    press("Add a person");
    type("Sign-in name", "Greet");
    answer("Add and make a link");
    await screen.findByRole("heading", { name: "Invite link for greet" });
    expect(server.sent).toEqual([
      ["POST", "", { sign_in_name: "greet", group_ids: [] }],
    ]);
  });

  it("leaves a reader alone who went elsewhere before the answer", async () => {
    fakePeople([NORA]);
    const { rerender } = render(<Elsewhere isIn />);
    await screen.findByText("nora (you)");
    press("Add a person");
    type("Sign-in name", "greet");
    answer("Add and make a link");
    rerender(<Elsewhere isIn={false} />);
    await new Promise((resolve) => setTimeout(resolve, 20));
    expect(screen.getByTestId("address")).toHaveTextContent(/^\?page=people$/);
  });

  it("keeps the dialog and the name when the server refuses it", async () => {
    const server = fakePeople();
    server.refusal = {
      code: "sign_in_name_used",
      error: "greet was used on this server before.",
      field: "sign_in_name",
    };
    show();
    await screen.findByText("nora (you)");
    press("Add a person");
    type("Sign-in name", "greet");
    answer("Add and make a link");
    expect(await screen.findByRole("alert")).toHaveTextContent(
      "greet was used on this server before.",
    );
    expect(screen.getByLabelText("Sign-in name")).toHaveValue("greet");
    expect(screen.getByLabelText("Sign-in name")).toHaveFocus();
    expect(screen.getByLabelText("Sign-in name")).toBeInvalid();
  });

  it("makes a new link in place of one that waits, at the public address", async () => {
    const server = fakePeople();
    server.address = "https://notes.example.org";
    await showPerson("lotte");
    press("Make a new link");
    expect(
      inDialog().getByText(/The link you made for lotte before stops working/),
    ).toBeVisible();
    expect(server.sent).toEqual([]);
    answer("Make a new link");
    expect(
      await screen.findByText("https://notes.example.org/invite#again"),
    ).toBeVisible();
    expect(server.sent).toEqual([["POST", "id-lotte/invite", {}]]);
  });
});

describe("getting someone back in", () => {
  it("makes a reset link after a proof, shows it once, and cancels it", async () => {
    const server = fakePeople();
    await showPerson("tomas");
    press("Make a reset link");
    expect(screen.getByRole("dialog")).toHaveTextContent(
      "The link asks for their authenticator code before they choose a new one.",
    );
    type(CODE, RIGHT_CODE);
    answer("Make the link");
    const link = await screen.findByRole("dialog", {
      name: "Reset link for tomas",
    });
    expect(link).toHaveTextContent(`${window.location.origin}/reset#back-in`);
    expect(link).toHaveTextContent("It asks for their authenticator code");
    expect(link).toHaveTextContent("It works once, for 24 hours.");
    // Gone for good, so not by accident.
    fireEvent.keyDown(document, { key: "Escape" });
    answer("Done");

    expect(
      screen.getByText(
        "A reset link is waiting to be used. It runs out in 24 hours.",
      ),
    ).toBeVisible();
    press("Make a new link");
    expect(screen.getByRole("dialog")).toHaveTextContent(
      "The link that is waiting now stops working.",
    );
    answer("Cancel");
    press("Cancel the link");
    expect(
      await screen.findByText("The reset link for tomas no longer works."),
    ).toBeVisible();
    expect(screen.queryByText(/is waiting to be used/)).toBeNull();
    // The button went with the link.
    await waitFor(() =>
      expect(screen.getByRole("heading", { name: "tomas" })).toHaveFocus(),
    );
    expect(server.sent).toEqual([
      ["POST", "id-tomas/reset-link", { proof: RIGHT_CODE }],
      ["POST", "id-tomas/reset-link/cancel", {}],
    ]);
  });

  it("removes the code of a lost phone, and warns who gets a link after it", async () => {
    const server = fakePeople();
    await showPerson("ines");
    press("Remove ines's authenticator code");
    expect(screen.getByRole("dialog")).toHaveTextContent(
      "Until then their password alone lets someone in.",
    );
    type(CODE, RIGHT_CODE);
    answer("Remove the code");
    expect(
      await screen.findByText(
        "ines is signed out everywhere and sets up a new code at the next sign-in.",
      ),
    ).toBeVisible();
    expect(server.sent).toEqual([
      ["POST", "id-ines/authenticator/remove", { proof: RIGHT_CODE }],
    ]);
    expect(
      screen.queryByRole("button", { name: /authenticator code/ }),
    ).toBeNull();
    await waitFor(() =>
      expect(screen.getByRole("heading", { name: "ines" })).toHaveFocus(),
    );

    press("Make a reset link");
    expect(screen.getByRole("dialog")).toHaveTextContent(
      "They have no authenticator code, so whoever opens the link gets in. Send it only to them.",
    );
    answer("Make the link");
    expect(
      await screen.findByText(/It lets them choose a password\./),
    ).toBeVisible();
  });

  it("signs somebody out everywhere, without showing their devices", async () => {
    const server = fakePeople();
    await showPerson("tomas");
    expect(lineOf("Sign them out everywhere")).toHaveTextContent(
      "Only tomas sees the list of their devices.",
    );
    press("Sign out everywhere");
    type(CODE, RIGHT_CODE);
    answer("Sign tomas out");
    expect(
      await screen.findByText("tomas is signed out everywhere."),
    ).toBeVisible();
    expect(server.sent).toEqual([
      ["POST", "id-tomas/sign-ins/end", { proof: RIGHT_CODE }],
    ]);
  });

  it("says what fits someone who may do without a code", async () => {
    fakePeople([
      NORA,
      { ...TOMAS, signs_in_with: ["password"], code_optional: true },
    ]);
    await showPerson("tomas");
    expect(
      screen.getByText(/A password of at least 15 characters does for them/),
    ).toBeVisible();
    press("Admin");
    expect(screen.getByRole("dialog")).toHaveTextContent(
      "An admin needs a code from their phone, and tomas has none.",
    );
  });

  it("says what fits someone who has the outside service only (#1048)", async () => {
    fakePeople([
      NORA,
      {
        ...TOMAS,
        signs_in_with: [],
        tie: { service: "Pocket ID", account: "tom", waiting: false },
      },
    ]);
    await showPerson("tomas");
    expect(lineOf("Password")).toHaveTextContent(
      "None. A reset link gives them one, for when they can't sign in at Pocket ID.",
    );
    expect(lineOf("Authenticator code")).toHaveTextContent(
      "None. They are asked to set one up when Pocket ID doesn't say",
    );
    press("Make a reset link");
    expect(screen.getByRole("dialog")).toHaveTextContent(
      "The link gives them a password, and that account stays connected.",
    );
    answer("Cancel");
    press("Admin");
    expect(screen.getByRole("dialog")).toHaveTextContent(
      "signed out wherever they came in without a passkey or a code at Pocket ID.",
    );
    cleanup();
    fakePeople([
      NORA,
      {
        ...TOMAS,
        signs_in_with: ["authenticator"],
        tie: { service: "Pocket ID", account: "tom", waiting: false },
      },
    ]);
    await showPerson("tomas");
    press("Remove tomas's authenticator code");
    expect(screen.getByRole("dialog")).toHaveTextContent(
      "They get back in at Pocket ID, and set up a new code only when it doesn't say",
    );
    expect(screen.getByRole("dialog")).not.toHaveTextContent("their password");
  });

  it("is offered for neither the reader nor someone who has not joined", async () => {
    fakePeople();
    await showPerson("nora");
    expect(screen.queryByText("Ways in")).toBeNull();
    cleanup();
    await showPerson("lotte");
    expect(screen.queryByText("Ways in")).toBeNull();
  });

  it("says who signs in through the outside service (#1047)", async () => {
    const tie = { service: "Pocket ID", account: "tom", waiting: false };
    fakePeople([
      { ...NORA, tie: { ...tie, waiting: true } },
      { ...TOMAS, tie },
    ]);
    show();
    await screen.findByText("tomas");
    expect(lineOf("tomas")).toHaveTextContent(
      "Signs in with a password, an authenticator code and Pocket ID (tom)",
    );
    // One that waits lets nobody in (#1049).
    expect(lineOf("nora (you)")).toHaveTextContent(
      "Signs in with a password and an authenticator code · Pocket ID: tom, waiting",
    );
  });

  it("says in the list that a link waits, and lets the reader end their own", async () => {
    const reset_link = {
      ends_at: "2026-12-31T07:00:00Z",
      made_on_server: true,
    };
    fakePeople([{ ...NORA, reset_link }, TOMAS]);
    show();
    await screen.findByText("nora (you)");
    expect(lineOf("nora (you)")).toHaveTextContent(
      "Signs in with a password and an authenticator code · A reset link is waiting. It runs out in 21 hoursreset link waiting",
    );
    press("nora (you)");
    press("Cancel the link");
    expect(
      await screen.findByText("The reset link for nora no longer works."),
    ).toBeVisible();
  });
});

describe("the admin role", () => {
  it("is given after a proof, and says so", async () => {
    const server = fakePeople();
    await showPerson("tomas");
    const toggle = () => screen.getByRole("button", { name: "Admin" });
    expect(toggle()).toHaveAttribute("aria-pressed", "false");
    fireEvent.click(toggle());
    answer("Make admin");
    expect(server.sent).toEqual([]);
    type(CODE, RIGHT_CODE);
    answer("Make admin");
    expect(await screen.findByText("tomas is an admin now.")).toBeVisible();
    expect(server.sent).toEqual([
      ["PUT", "id-tomas/admin", { admin: true, proof: RIGHT_CODE }],
    ]);
    expect(toggle()).toHaveAttribute("aria-pressed", "true");
    expect(screen.queryByRole("dialog")).toBeNull();
  });

  it("is given up only while somebody else keeps it, and takes the buttons along", async () => {
    fakePeople();
    await showPerson("nora");
    press("Admin");
    expect(
      inDialog().getByText("ines", { exact: false, selector: "p" }),
    ).toHaveTextContent("Only ines can make you an admin again.");
    expect(
      inDialog().getByText(
        "You keep your own Vaults and everything shared with you. You no longer see this server's settings or the Vaults of others.",
      ),
    ).toBeVisible();
    type(CODE, RIGHT_CODE);
    answer("Stop being an admin");
    expect(
      await screen.findByText("You are no longer an admin."),
    ).toBeVisible();
    expect(screen.queryByRole("button", { name: "Add a person" })).toBeNull();
  });

  it("says what somebody keeps when it is taken from them", async () => {
    fakePeople();
    await showPerson("ines");
    press("Admin");
    expect(
      inDialog().getByText(
        "ines keeps their own Vaults and everything shared with them. They no longer see this server's settings.",
      ),
    ).toBeVisible();
  });

  it("says which admin keys stop with it", async () => {
    const key = (id: string, name: string, over = {}) =>
      aKey({
        id,
        name,
        level: "admin",
        ends_at: "2027-03-30T10:00:00Z",
        ...over,
      });
    fakePeople([
      {
        ...NORA,
        agent_keys: [
          key("1", "House keeper"),
          key("2", "Old one", { ended: true }),
          key("3", "Codex", { level: "manage" }),
        ],
      },
      { ...INES, agent_keys: [key("4", "Night shift"), key("5", "Robot")] },
      TOMAS,
    ]);
    await showPerson("nora");
    press("Admin");
    expect(inDialog().getByText(/House keeper/)).toHaveTextContent(
      "Your admin key House keeper stops at once. Other agent keys keep working.",
    );
    cleanup();
    await showPerson("ines");
    press("Admin");
    expect(inDialog().getByText(/Night shift/)).toHaveTextContent(
      "Their admin keys Night shift and Robot stop at once. Other agent keys keep working.",
    );
  });

  it("cannot be taken from the last admin, who cannot be removed", async () => {
    fakePeople([NORA, TOMAS]);
    await showPerson("nora");
    expect(screen.getByRole("button", { name: "Admin" })).toBeDisabled();
    expect(
      screen.getByText(/You are the only admin, and a server always needs one/),
    ).toBeVisible();
    expect(screen.queryByRole("button", { name: /^Remove/ })).toBeNull();
  });

  it("does not count an admin who can't sign in (#1049)", async () => {
    fakePeople([NORA, { ...INES, signs_in_with: ["authenticator"] }]);
    await showPerson("nora");
    expect(screen.getByRole("button", { name: "Admin" })).toBeDisabled();
    expect(
      screen.getByText(/You are the only admin who can sign in, and a server/),
    ).toBeVisible();
    expect(
      screen.queryByRole("button", { name: /^Remove yourself/ }),
    ).toBeNull();
  });

  it("can be taken from an admin who can't sign in either (#1049)", async () => {
    fakePeople([
      { ...NORA, signs_in_with: ["authenticator"] },
      { ...INES, signs_in_with: ["authenticator"] },
    ]);
    await showPerson("ines");
    expect(screen.getByRole("button", { name: "Admin" })).toBeEnabled();
    expect(screen.queryByText(/only admin/)).toBeNull();
  });

  it("says that a code taken from someone without a way in opens nothing (#1049)", async () => {
    const waits = { service: "Authelia", account: "ines.m", waiting: true };
    fakePeople([
      NORA,
      { ...INES, signs_in_with: ["authenticator"], tie: waits },
    ]);
    await showPerson("ines");
    press(/^Remove .*code/);
    expect(screen.getByRole("dialog")).toHaveTextContent(
      "They have no way in now, so they also need a reset link before they can sign in again.",
    );
  });

  it("keeps its words when the other admin goes meanwhile", async () => {
    const server = fakePeople();
    await showPerson("nora");
    press("Admin");
    server.refusal = { code: "last_admin", error: "Someone has to be admin." };
    server.people = [NORA, TOMAS];
    type(CODE, RIGHT_CODE);
    answer("Stop being an admin");
    expect(await inDialog().findByRole("alert")).toHaveTextContent(
      "Someone has to be admin.",
    );
    expect(
      inDialog().getByText("ines", { exact: false, selector: "p" }),
    ).toHaveTextContent("Only ines can make you an admin again.");
  });

  it("says why nothing happened to someone who is gone", async () => {
    const server = fakePeople();
    await showPerson("tomas");
    press("Rename");
    server.refusal = {
      code: "person_not_found",
      error: "That person is not on this server any more.",
    };
    server.people = [NORA, INES];
    type("New sign-in name", "thomas");
    answer("Rename");
    expect(
      await screen.findByText("That person is not on this server any more."),
    ).toBeVisible();
    expect(screen.queryByRole("dialog")).toBeNull();
  });

  it("says why nothing happened to someone who lost the role meanwhile", async () => {
    const server = fakePeople();
    await showPerson("tomas");
    server.refusal = {
      code: "not_an_admin",
      error: "Only an admin can do that.",
    };
    server.people = [{ ...NORA, admin: false }, INES, TOMAS];
    press("Remove tomas");
    answer("Remove tomas");
    expect(await screen.findByText("Only an admin can do that.")).toBeVisible();
    expect(screen.queryByRole("dialog")).toBeNull();
  });
});

describe("renaming", () => {
  it("shows the new name, also to the sign-in page when it is the reader's", async () => {
    const server = fakePeople();
    await showPerson("nora");
    press("Rename");
    expect(screen.getByLabelText("New sign-in name")).toHaveValue("nora");
    type("New sign-in name", "eleanor");
    answer("Rename");
    expect(
      await screen.findByText("nora is now called eleanor."),
    ).toBeVisible();
    expect(server.sent).toEqual([
      ["PUT", "id-nora/sign-in-name", { sign_in_name: "eleanor" }],
    ]);
    expect(
      screen.getByRole("heading", { name: "eleanor (you)" }),
    ).toBeVisible();
    await waitFor(() => expect(lastSignedInAs()).toBe("eleanor"));
  });

  it.each([
    ["lotte", "They have not signed in yet. The invite link they have keeps"],
    ["bram", "They have not signed in yet, and their invite link ran out."],
  ])("says how the invite of %s stands", async (name, words) => {
    fakePeople();
    await showPerson(name);
    press("Rename");
    expect(inDialog().getByText(words, { exact: false })).toBeVisible();
  });
});

describe("removing", () => {
  it("warns of what a public demo would then show", async () => {
    const server = fakePeople([NORA, { ...TOMAS, demo_person: "here" }]);
    await showPerson("tomas");
    press("Remove tomas");
    expect(screen.getByRole("dialog")).toHaveTextContent(
      "On a public demo, visitors look around as tomas. Without tomas they get the notes of every Vault, until you pick someone else under Public demo.",
    );
    answer("Remove tomas");
    expect(
      await screen.findByText(/^tomas was removed\. No note was deleted\./),
    ).toHaveTextContent(/for a public demo any more\.$/);
    expect(server.sent).toHaveLength(1);
  });

  it("warns that a demo would not start without someone the setup file names", async () => {
    fakePeople([NORA, { ...TOMAS, demo_person: "on_server" }]);
    await showPerson("tomas");
    press("Remove tomas");
    expect(screen.getByRole("dialog")).toHaveTextContent(
      "Without tomas this server would not start as a demo, until that line is changed.",
    );
  });

  it("lets an admin go themselves while another stays", async () => {
    const server = fakePeople();
    await showPerson("nora");
    press("Remove yourself");
    expect(
      inDialog().getByText(/You are signed out everywhere, here too/),
    ).toBeVisible();
    type(CODE, RIGHT_CODE);
    answer("Remove yourself");
    await waitFor(() =>
      expect(server.sent).toEqual([
        ["POST", "id-nora/remove", { proof: RIGHT_CODE }],
      ]),
    );
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
  });

  it("asks no proof for someone who is no admin, and goes back to the list", async () => {
    const server = fakePeople();
    await showPerson("tomas");
    press("Remove tomas");
    expect(screen.queryByLabelText(CODE)).toBeNull();
    expect(
      inDialog().getByText(
        "The name tomas can't be given to anyone else later.",
      ),
    ).toBeVisible();
    answer("Remove tomas");
    expect(
      await screen.findByText("tomas was removed. No note was deleted."),
    ).toBeVisible();
    expect(server.sent).toEqual([["POST", "id-tomas/remove", {}]]);
    expect(screen.queryByRole("button", { name: "tomas" })).toBeNull();
    expect(screen.getByRole("button", { name: "ines" })).toBeVisible();
  });

  it("asks a proof for an admin", async () => {
    fakePeople();
    await showPerson("ines");
    press("Remove ines");
    expect(screen.getByLabelText(CODE)).toBeVisible();
  });

  it("says that an invite stops, and not that the name is spent", async () => {
    fakePeople();
    await showPerson("bram");
    expect(
      screen.getByText("The invite link ran out before bram used it."),
    ).toBeVisible();
    press("Remove bram");
    expect(
      inDialog().getByText(/Their invite link stops working/),
    ).toBeVisible();
    expect(inDialog().queryByText(/can't be given/)).toBeNull();
  });
});

describe("an account at the outside sign-in service (#1049)", () => {
  const TIE = { service: "Pocket ID", account: "tomas.v", waiting: false };
  const REMOVAL = "id-tomas/sign-in-service/remove";

  it("is removed with a proof, and never the reader's own", async () => {
    const server = fakePeople([
      { ...NORA, tie: TIE },
      { ...TOMAS, tie: TIE },
    ]);
    await showPerson("tomas");
    expect(lineOf("Pocket ID: tomas.v")).toHaveTextContent(
      "Their account at the outside sign-in service.",
    );
    press("Remove Pocket ID from tomas");
    const dialog = screen.getByRole("dialog", {
      name: "Remove Pocket ID from tomas?",
    });
    expect(dialog).toHaveTextContent(
      "tomas can no longer sign in with Pocket ID, and the browsers where they did are signed out now.",
    );
    expect(dialog).not.toHaveTextContent("only way");
    type(CODE, RIGHT_CODE);
    answer("Remove it");
    expect(await screen.findByText("Removed.")).toBeVisible();
    expect(server.sent).toEqual([["POST", REMOVAL, { proof: RIGHT_CODE }]]);
    expect(screen.queryByText(/^Pocket ID:/)).toBeNull();
    cleanup();
    await showPerson("nora");
    expect(screen.queryByRole("button", { name: /Pocket ID/ })).toBeNull();
  });

  it("warns when it is the only way in, and goes on to the reset link", async () => {
    fakePeople([
      NORA,
      {
        ...TOMAS,
        signs_in_with: [],
        tie: { service: "Pocket ID", waiting: false },
      },
    ]);
    await showPerson("tomas");
    expect(lineOf("Pocket ID: connected")).toBeVisible();
    press("Remove Pocket ID from tomas");
    expect(screen.getByRole("dialog")).toHaveTextContent(
      "This is the only way tomas can sign in. Make them a reset link right after, so they can choose a password.",
    );
    type(CODE, RIGHT_CODE);
    answer("Remove it");
    const next = await screen.findByRole("dialog", {
      name: "Make a reset link for tomas?",
    });
    expect(next).toHaveTextContent(
      "The link gives them a password to sign in with.",
    );
    expect(screen.getByText("tomas has no way in now.")).toBeVisible();
    answer("Cancel");
    expect(screen.getByText("Has no way in now")).toBeVisible();
    expect(lineOf("Password")).toHaveTextContent(
      "None, and nothing else lets them in. A reset link gives them one.",
    );
  });

  it("says that one waits, and what removing it does", async () => {
    const waits = { service: "Authelia", account: "ines.m", waiting: true };
    fakePeople([NORA, { ...INES, tie: waits }]);
    show();
    await screen.findByText("ines");
    expect(lineOf("ines")).toHaveTextContent(
      "Signs in with a password and an authenticator code · Authelia: ines.m, waiting: that service is no longer connected",
    );
    press("ines");
    expect(lineOf("Authelia: ines.m")).toHaveTextContent(
      "waiting Authelia is no longer connected to this server, so this opens nothing for now.",
    );
    press("Remove Authelia from ines");
    expect(screen.getByRole("dialog")).toHaveTextContent(
      "Authelia is not connected any more, so ines can't sign in with it today either. A browser that is still signed in from before is signed out now. If it comes back, ines has to connect it again.",
    );
  });
});
