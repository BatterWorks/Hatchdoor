import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";

import { onUnauthorized } from "../../api/api";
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

  fireEvent.click(screen.getByRole("button", { name: "Sign out" }));

  await vi.waitFor(() => expect(refused).toHaveBeenCalledWith("hatchdoor"));
  expect(fetchMock.mock.calls.at(-1)?.[0]).toBe("/api/v1/sign-out");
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
