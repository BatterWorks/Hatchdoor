// What a visitor to a public demo reads at the last step of each kind of change
// (#1053). The fake servers refuse with the code of the real one,
// and with other words.

import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
  within,
} from "@testing-library/react";
import type { ReactNode } from "react";
import { MemoryRouter, useLocation, useNavigate } from "react-router-dom";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { onUnauthorized } from "../../api/api";
import { noteVisiting } from "../../lib/visiting";
import {
  hearCornerCard,
  isRefused,
  NO,
  refuseEveryChange,
} from "../../test/demo";
import { aKey, fakeOwnPage, stopTheClock } from "../../test/ownPageServer";
import { fakePeople } from "../../test/peopleServer";
import { fakeSharing } from "../../test/sharingServer";
import { refreshVaultCollection } from "../../vaults";
import { PeopleAndGroups } from "../people";
import { SettingsPage } from "../settings/SettingsPage";
import { YourSignIn } from "./YourSignIn";

beforeEach(() => {
  stopTheClock();
  noteVisiting(true);
});

afterEach(() => {
  cleanup();
  noteVisiting(false);
  onUnauthorized(null);
  vi.useRealTimers();
  vi.restoreAllMocks();
  window.localStorage.clear();
});

function Address() {
  const navigate = useNavigate();
  return (
    <>
      <p data-testid="address">{useLocation().search}</p>
      <button onClick={() => navigate(-1)}>Back</button>
    </>
  );
}
const address = () => screen.getByTestId("address").textContent;
const show = (page: ReactNode, search: string) =>
  render(
    <MemoryRouter initialEntries={[`/settings${search}`]}>
      {page}
      <Address />
    </MemoryRouter>,
  );
const press = (name: string | RegExp) =>
  fireEvent.click(screen.getByRole("button", { name }));
const type = (label: string, value: string) =>
  fireEvent.change(screen.getByLabelText(label, { selector: "input" }), {
    target: { value },
  });

/** Nothing on the page says it: the corner card does. */
async function isInTheCorner(corner: () => void) {
  await waitFor(() => expect(corner).toHaveBeenCalledOnce());
  expect(screen.queryByText(NO)).toBeNull();
  expect(screen.queryByText(/This is a demo, so/)).toBeNull();
}

describe("a form", () => {
  it("keeps the name of a new person, and shows no link", async () => {
    fakePeople();
    const sent = refuseEveryChange();
    const corner = hearCornerCard();
    show(<PeopleAndGroups />, "?page=people");
    fireEvent.click(
      await screen.findByRole("button", { name: "Add a person" }),
    );
    type("Sign-in name", "emma");
    press("Add and make a link");
    await isRefused();
    expect(sent).toEqual(["POST /api/v1/people"]);
    expect(screen.getByLabelText("Sign-in name")).toHaveValue("emma");
    expect(corner).not.toHaveBeenCalled();
    expect(screen.queryByText(/invite#/)).toBeNull();

    press("Close");
    expect(screen.queryByRole("dialog")).toBeNull();
  });

  it("makes no reset link", async () => {
    fakePeople();
    const sent = refuseEveryChange();
    show(<PeopleAndGroups />, "?page=people&person=id-tomas");
    fireEvent.click(
      await screen.findByRole("button", { name: "Make a reset link" }),
    );
    fireEvent.click(
      within(screen.getByRole("dialog")).getByRole("button", {
        name: "Make the link",
      }),
    );
    await isRefused();
    expect(sent).toHaveLength(1);
    expect(screen.queryByText(/reset#/)).toBeNull();
  });

  it("keeps what was filled in for a new key", async () => {
    fakeOwnPage();
    refuseEveryChange();
    show(<YourSignIn />, "?page=you&open=new-key");
    await screen.findByRole("heading", { name: "Make an agent key" });
    type("Name", "Codex");
    fireEvent.click(screen.getByRole("radio", { name: /^Read and write/ }));
    press("Make the key");
    await isRefused();
    expect(screen.getByLabelText("Name")).toHaveValue("Codex");
    expect(
      screen.getByRole("radio", { name: /^Read and write/ }),
    ).toBeChecked();
    press("Close");
    expect(address()).toBe("?page=you&open=keys");
  });

  it("leaves no other button on a key that changes", async () => {
    fakeOwnPage({ agent_keys: [aKey()] });
    refuseEveryChange();
    show(<YourSignIn />, "?page=you&open=key&key=key-1");
    fireEvent.change(await screen.findByLabelText("Name"), {
      target: { value: "Another" },
    });
    press("Save");
    await isRefused();
    expect(screen.queryByText("Cancel this key")).toBeNull();
  });

  it("does not change a password, whose fields are switched off", async () => {
    fakeOwnPage();
    refuseEveryChange();
    show(<YourSignIn />, "?page=you&open=password");
    fireEvent.click(
      await screen.findByRole("button", { name: "Change password" }),
    );
    await isRefused();
  });
});

describe("a page that was open before the switch went on", () => {
  beforeEach(() => noteVisiting(false));

  it("says no where it asks for the code alone", async () => {
    fakeOwnPage({ proved_until: null });
    refuseEveryChange();
    show(<YourSignIn />, "?page=you&open=sign-in");
    fireEvent.click(await screen.findByRole("button", { name: /new phone/i }));
    type("The code from your phone", "123456");
    await isRefused();
    press("Close");
    expect(screen.queryByRole("dialog")).toBeNull();
  });

  it("says no where it asks to go to the outside service", async () => {
    fakeOwnPage({
      proved_until: null,
      authenticator: null,
      password: null,
      sign_in_service: "Pocket ID",
      tie: { service: "Pocket ID", account: "lotte", waiting: false },
    });
    refuseEveryChange();
    show(<YourSignIn />, "?page=you&open=password");
    fireEvent.click(
      await screen.findByRole("button", { name: "Go to Pocket ID" }),
    );
    await isRefused();
    press("Close");
    expect(screen.queryByRole("dialog")).toBeNull();
  });

  it("says no under the code of a new phone", async () => {
    fakeOwnPage({ proved_until: "2026-12-30T10:15:00Z" });
    show(<YourSignIn />, "?page=you&open=new-phone");
    const digits = await screen.findByPlaceholderText("000000");
    refuseEveryChange();
    fireEvent.change(digits, { target: { value: "123456" } });
    press("Use the new phone");
    await isRefused();
    expect(digits).toHaveValue("123456");
  });
});

describe("the Share window", () => {
  const HOUSE = {
    name: "House",
    owner: "nora",
    grants: { lotte: "read" as const },
  };
  it("says no under the row that adds someone, and keeps the choice", async () => {
    fakeSharing({ viewer: "nora", vaults: [HOUSE] });
    refuseEveryChange();
    const corner = hearCornerCard();
    show(<SettingsPage />, "?vault=vault-House");
    fireEvent.click(await screen.findByRole("button", { name: "Share" }));
    const dialog = within(await screen.findByRole("dialog"));
    fireEvent.change(dialog.getByLabelText("Level"), {
      target: { value: "read_write" },
    });
    fireEvent.click(dialog.getByRole("button", { name: "Share" }));

    const said = await dialog.findByText(NO);
    expect(said.previousElementSibling).toContainElement(
      dialog.getByLabelText("Level"),
    );
    expect(dialog.getByLabelText("Level")).toHaveValue("read_write");
    expect(dialog.getByRole("button", { name: "Done" })).toBeEnabled();
    expect(corner).not.toHaveBeenCalled();
  });
});

describe("a change made with one press", () => {
  it("leaves them signed in", async () => {
    const left = vi.fn();
    onUnauthorized(left);
    fakeOwnPage();
    refuseEveryChange();
    const corner = hearCornerCard();
    show(<YourSignIn />, "?page=you");
    await screen.findByText("lotte");
    press("Sign out");
    await isInTheCorner(corner);
    expect(left).not.toHaveBeenCalled();
  });

  it("makes no new invite link", async () => {
    fakePeople();
    const sent = refuseEveryChange();
    const corner = hearCornerCard();
    show(<PeopleAndGroups />, "?page=people&person=id-lotte");
    fireEvent.click(
      await screen.findByRole("button", { name: "Make a new link" }),
    );
    fireEvent.click(
      within(screen.getByRole("dialog")).getByRole("button", {
        name: "Make a new link",
      }),
    );
    await isInTheCorner(corner);
    expect(sent).toEqual(["POST /api/v1/people/id-lotte/invite"]);
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(screen.queryByText(/invite#/)).toBeNull();
  });

  it("opens no form for a new phone, and no code to scan", async () => {
    fakeOwnPage();
    refuseEveryChange();
    const corner = hearCornerCard();
    show(<YourSignIn />, "?page=you&open=new-phone");
    await isInTheCorner(corner);
    await waitFor(() => expect(address()).toBe("?page=you&open=sign-in"));
  });

  it("lets the browser's Back out of the page of a new phone", async () => {
    fakeOwnPage();
    refuseEveryChange();
    const corner = hearCornerCard();
    show(<YourSignIn />, "?page=you&open=sign-in");
    fireEvent.click(await screen.findByRole("button", { name: /new phone/i }));
    await isInTheCorner(corner);
    await waitFor(() => expect(address()).toBe("?page=you&open=sign-in"));
    press("Back");
    expect(address()).toBe("?page=you&open=sign-in");
    await act(async () => {});
    expect(corner).toHaveBeenCalledOnce();
  });

  it("changes no square of the table", async () => {
    fakeSharing({
      viewer: "nora",
      vaults: [{ name: "House", owner: "nora", grants: { wim: "read" } }],
    });
    refuseEveryChange();
    const corner = hearCornerCard();
    show(<SettingsPage />, "?page=access");
    fireEvent.click(await screen.findByRole("button", { name: /wim.*House/ }));
    fireEvent.click(screen.getByRole("menuitemradio", { name: "No access" }));
    await isInTheCorner(corner);
    expect(
      screen.getByRole("button", { name: /wim.*House/ }),
    ).toHaveTextContent("Read");
  });

  it("does not pause a Vault", async () => {
    fakeSharing({
      viewer: "nora",
      vaults: [{ name: "House", owner: "nora", grants: {} }],
    });
    await act(async () => {
      await refreshVaultCollection();
    });
    refuseEveryChange();
    const corner = hearCornerCard();
    show(<SettingsPage />, "?vault=vault-House");
    fireEvent.click(await screen.findByRole("button", { name: "Pause Vault" }));
    await isInTheCorner(corner);
    expect(screen.queryByText(/Nothing changed/)).toBeNull();
  });
});
