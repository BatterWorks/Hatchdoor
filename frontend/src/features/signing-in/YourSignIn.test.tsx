import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";

import { onUnauthorized } from "../../api/api";
import { lastSignedInAs, readSession } from "./signInApi";
import { YourSignIn } from "./YourSignIn";

afterEach(() => {
  cleanup();
  onUnauthorized(null);
  vi.restoreAllMocks();
});

const SESSION = {
  state: "signed_in",
  person: { sign_in_name: "lotte", admin: true },
};

it("says who is signed in, and hands over to the sign-in page after signing out", async () => {
  const refused = vi.fn();
  onUnauthorized(refused);
  const fetchMock = vi
    .spyOn(globalThis, "fetch")
    .mockImplementation(async (input) =>
      String(input) === "/api/v1/session"
        ? new Response(JSON.stringify(SESSION))
        : new Response(null, { status: 204 }),
    );
  render(<YourSignIn />);
  expect(await screen.findByText("lotte")).toBeVisible();
  expect(refused).not.toHaveBeenCalled();
  expect(lastSignedInAs()).toBe("lotte");

  fireEvent.click(screen.getByRole("button", { name: "Sign out" }));

  await vi.waitFor(() => expect(refused).toHaveBeenCalledWith("hatchdoor"));
  expect(fetchMock.mock.calls.at(-1)?.[0]).toBe("/api/v1/sign-out");
  // The next person at this browser is not greeted by the name.
  expect(lastSignedInAs()).toBeNull();
  expect(window.localStorage.getItem("hatchdoor.signedInAs")).toBeNull();
});

it("stays, and says so, when the server could not be reached to sign out", async () => {
  const refused = vi.fn();
  onUnauthorized(refused);
  vi.spyOn(globalThis, "fetch").mockImplementation(async (input) => {
    if (String(input) === "/api/v1/session") {
      return new Response(JSON.stringify(SESSION));
    }
    throw new TypeError("Failed to fetch");
  });
  render(<YourSignIn />);

  fireEvent.click(screen.getByRole("button", { name: "Sign out" }));

  expect(await screen.findByRole("alert")).toHaveTextContent(
    "Could not reach the Hatchdoor server.",
  );
  expect(refused).not.toHaveBeenCalled();
});

it("knows who signed in last, in this tab or another", async () => {
  const fetchMock = vi.spyOn(globalThis, "fetch");
  const signedIn = (name: string) =>
    fetchMock.mockResolvedValueOnce(
      new Response(
        JSON.stringify({
          state: "signed_in",
          person: { sign_in_name: name, admin: true },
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
