// What a public demo does to the fake servers of these tests: it answers every
// read as they do, and refuses every change.

import { screen, within } from "@testing-library/react";
import { expect, onTestFinished, vi } from "vitest";

import { onNothingChanges } from "../lib/nothingChanges";

/** What the app says to a change. */
export const NO = "This is a demo. Nothing can be changed here.";

/** From now on, refuse every change. Gives the ones that were sent, as
 * `"POST /api/v1/people"`. */
export function refuseEveryChange(): string[] {
  const sent: string[] = [];
  const fetch = vi.mocked(globalThis.fetch);
  const answer = fetch.getMockImplementation()!;
  fetch.mockImplementation(async (input, init) => {
    const method = init?.method ?? "GET";
    if (method === "GET") {
      return answer(input, init);
    }
    sent.push(`${method} ${String(input)}`);
    // Not the words of the real server, so that a test sees the app use its own.
    // `message` is how the routes of the Vaults say it.
    const error = "This is a demo, so nothing can be changed here.";
    return new Response(
      JSON.stringify({ code: "demo_read_only", error, message: error }),
      { status: 403 },
    );
  });
  return sent;
}

/** Counts how often the corner card was asked to say it. */
export function hearCornerCard() {
  const said = vi.fn();
  onTestFinished(onNothingChanges(said));
  return said;
}

/** The form says no, and only its way out is left. */
export async function isRefused() {
  const said = await screen.findByRole("alert");
  expect(said).toHaveTextContent(NO);
  const left = within(said.nextElementSibling as HTMLElement);
  expect(left.getAllByRole("button").map((each) => each.textContent)).toEqual([
    "Close",
  ]);
  expect(left.getByRole("button")).toHaveFocus();
}
