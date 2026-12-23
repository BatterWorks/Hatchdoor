import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
} from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";

import { WriteNotice } from "./WriteNotice";

afterEach(cleanup);

describe("WriteNotice", () => {
  it("fills a status region that was already on the page, so it is announced", () => {
    const { rerender } = render(
      <WriteNotice warnings={[]} notice={null} onDismiss={() => {}} />,
    );
    const region = screen.getByRole("status");
    expect(region).toBeEmptyDOMElement();

    rerender(
      <WriteNotice
        warnings={[]}
        notice={{
          message: "Moved to trash.",
          action: { label: "Undo", run: async () => {} },
        }}
        onDismiss={() => {}}
      />,
    );

    expect(screen.getByRole("status")).toBe(region);
    expect(region).toHaveTextContent("Moved to trash.");
    expect(region).toContainElement(
      screen.getByRole("button", { name: "Undo" }),
    );
  });

  it("runs its action once however often it is pressed, and keeps the focus", async () => {
    let finish = () => {};
    const run = vi.fn(() => new Promise<void>((resolve) => (finish = resolve)));
    render(
      <WriteNotice
        warnings={[]}
        notice={{ message: "Moved to trash.", action: { label: "Undo", run } }}
        onDismiss={() => {}}
      />,
    );
    const undo = screen.getByRole("button", { name: "Undo" });
    undo.focus();

    fireEvent.click(undo);
    fireEvent.click(undo);

    expect(run).toHaveBeenCalledTimes(1);
    expect(undo).toHaveAttribute("aria-disabled", "true");
    expect(undo).toHaveFocus();

    await act(async () => finish());
    fireEvent.click(undo);
    expect(run).toHaveBeenCalledTimes(2);
    await act(async () => finish());
  });

  it("lets a newer notice's action run while an older one has not finished", async () => {
    const older = { label: "Undo", run: () => new Promise<void>(() => {}) };
    const newer = { label: "Undo", run: vi.fn(async () => {}) };
    const { rerender } = render(
      <WriteNotice
        warnings={[]}
        notice={{ message: "First.", action: older }}
        onDismiss={() => {}}
      />,
    );
    fireEvent.click(screen.getByRole("button", { name: "Undo" }));
    rerender(
      <WriteNotice
        warnings={[]}
        notice={{ message: "Second.", action: newer }}
        onDismiss={() => {}}
      />,
    );

    const undo = screen.getByRole("button", { name: "Undo" });
    expect(undo).toHaveAttribute("aria-disabled", "false");
    await act(async () => fireEvent.click(undo));
    expect(newer.run).toHaveBeenCalledTimes(1);
  });
});
