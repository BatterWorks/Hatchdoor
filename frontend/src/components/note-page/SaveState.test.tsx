import { cleanup, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";

import { SaveState } from "./SaveState";

describe("SaveState", () => {
  afterEach(cleanup);

  it("says Unsaved during the pause before a save goes out (#844)", () => {
    render(<SaveState status="idle" savedAt={null} unsaved />);
    expect(screen.getByText("Unsaved")).toBeInTheDocument();
  });

  it("says Saving while the save is out, unsaved text or not", () => {
    render(<SaveState status="saving" savedAt={null} unsaved />);
    expect(screen.getByText("Saving…")).toBeInTheDocument();
  });

  it("keeps Not saving over Unsaved once saving has stopped", () => {
    render(<SaveState status="error" savedAt={null} unsaved />);
    expect(screen.getByText("Not saving")).toBeInTheDocument();
  });

  it("says nothing for a note nobody has typed in", () => {
    const { container } = render(<SaveState status="idle" savedAt={null} />);
    expect(container).toBeEmptyDOMElement();
  });
});
