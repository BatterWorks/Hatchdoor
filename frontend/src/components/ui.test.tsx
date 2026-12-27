import { cleanup, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";

import { ShortcutKeys, StateBlock } from "./ui";

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
});

describe("StateBlock", () => {
  it("renders the plain empty shell by default", () => {
    const { container } = render(
      <StateBlock title="Nothing Here" description="Nothing to show yet." />,
    );

    const block = container.querySelector(".state-block");
    expect(block).not.toBeNull();
    expect(block).not.toHaveClass("error");
  });

  it("renders the documented error variant when tone is error (#141)", () => {
    const { container } = render(
      <StateBlock tone="error" title="Note Unavailable" description="boom" />,
    );

    expect(container.querySelector(".state-block.error")).not.toBeNull();
    expect(screen.getByText("Note Unavailable")).toBeInTheDocument();
  });
});

describe("ShortcutKeys", () => {
  it("writes the command key on Apple hardware (#844)", () => {
    vi.spyOn(window.navigator, "platform", "get").mockReturnValue("MacIntel");
    const { container } = render(<ShortcutKeys keys="K" />);

    expect(container).toHaveTextContent("⌘K");
  });

  it("writes Ctrl everywhere else, where there is no command key", () => {
    vi.spyOn(window.navigator, "platform", "get").mockReturnValue(
      "Linux x86_64",
    );
    const { container } = render(<ShortcutKeys keys="S" />);

    expect(container).toHaveTextContent("Ctrl+S");
  });
});
