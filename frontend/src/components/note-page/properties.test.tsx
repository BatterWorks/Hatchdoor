import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { useState } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";

import { parseFrontmatter } from "../../lib/markdown";
import { NoteProperties } from "./sections";

afterEach(() => cleanup());

function Harness({
  initialContent,
  onContentChange,
  editable = true,
}: {
  initialContent: string;
  onContentChange?: (next: string) => void;
  editable?: boolean;
}) {
  const [content, setContent] = useState(initialContent);
  return (
    <NoteProperties
      properties={parseFrontmatter(content).properties}
      content={content}
      editable={editable}
      collapsed={false}
      onToggleCollapsed={() => {}}
      onTagSelect={() => {}}
      onChange={(next) => {
        setContent(next);
        onContentChange?.(next);
      }}
    />
  );
}

const NOTE = `---
title: Home
tags:
  - work
  - urgent
---
# Body
`;

describe("editable frontmatter properties", () => {
  it("shows a property value as text until it is clicked", () => {
    render(<Harness initialContent={NOTE} />);

    expect(screen.queryByRole("textbox")).toBeNull();
    expect(screen.getByText("Home")).toBeInTheDocument();
  });

  it("opens an input on the clicked value", () => {
    render(<Harness initialContent={NOTE} />);

    fireEvent.click(screen.getByText("Home"));

    expect(screen.getByRole("textbox")).toHaveValue("Home");
  });

  it("writes the edited value back into the frontmatter only", () => {
    const onChange = vi.fn();
    render(<Harness initialContent={NOTE} onContentChange={onChange} />);

    fireEvent.click(screen.getByText("Home"));
    fireEvent.change(screen.getByRole("textbox"), {
      target: { value: "Homepage" },
    });
    fireEvent.blur(screen.getByRole("textbox"));

    expect(onChange).toHaveBeenCalledWith(
      "---\ntitle: Homepage\ntags:\n  - work\n  - urgent\n---\n# Body\n",
    );
  });

  it("edits a list property as comma separated values", () => {
    const onChange = vi.fn();
    render(<Harness initialContent={NOTE} onContentChange={onChange} />);

    fireEvent.click(screen.getByText("#work"));
    fireEvent.change(screen.getByRole("textbox"), {
      target: { value: "work, later" },
    });
    fireEvent.blur(screen.getByRole("textbox"));

    expect(onChange).toHaveBeenCalledWith(
      "---\ntitle: Home\ntags:\n  - work\n  - later\n---\n# Body\n",
    );
  });

  it("saves nothing when a property is opened and left unchanged (#817)", () => {
    const onChange = vi.fn();
    const note = '---\ntitle: "Home"\ntags: [debops, ansible]\n---\n# Body\n';
    render(<Harness initialContent={note} onContentChange={onChange} />);

    fireEvent.click(screen.getByText("#debops"));
    expect(screen.getByRole("textbox")).toHaveValue("debops, ansible");
    fireEvent.blur(screen.getByRole("textbox"));

    expect(onChange).not.toHaveBeenCalled();
  });

  it("keeps a flow-style tag list a list when it is edited (#817)", () => {
    const onChange = vi.fn();
    const note =
      '---\ntitle: Example\ntags: [debops, ansible]\nfirst_seen: "2026-11-23"\n---\n# Body\n';
    render(<Harness initialContent={note} onContentChange={onChange} />);

    fireEvent.click(screen.getByText("#debops"));
    fireEvent.change(screen.getByRole("textbox"), {
      target: { value: "debops, ansible, python" },
    });
    fireEvent.blur(screen.getByRole("textbox"));

    const written = onChange.mock.calls.at(-1)?.[0] as string;
    expect(written).toBe(
      '---\ntitle: Example\ntags: [debops, ansible, python]\nfirst_seen: "2026-11-23"\n---\n# Body\n',
    );
    expect(parseFrontmatter(written).properties.tags).toEqual([
      "debops",
      "ansible",
      "python",
    ]);
  });

  it("does not open an input in a read-only vault", () => {
    render(<Harness initialContent={NOTE} editable={false} />);

    fireEvent.click(screen.getByText("Home"));

    expect(screen.queryByRole("textbox")).toBeNull();
  });
});

describe("Vault provenance row (#140)", () => {
  it("renders nothing when there is no frontmatter and no vaultName", () => {
    const { container } = render(
      <NoteProperties
        properties={{}}
        collapsed={false}
        onToggleCollapsed={() => {}}
        onTagSelect={() => {}}
      />,
    );

    expect(container.firstChild).toBeNull();
  });

  it("renders a leading, non-editable Vault row on its own, with no frontmatter", () => {
    render(
      <NoteProperties
        properties={{}}
        vaultName="Alpha"
        collapsed={false}
        onToggleCollapsed={() => {}}
        onTagSelect={() => {}}
      />,
    );

    expect(screen.getByText("Vault")).toBeInTheDocument();
    expect(screen.getByText("Alpha")).toBeInTheDocument();

    // Not editable like a real frontmatter value: clicking it opens no input.
    fireEvent.click(screen.getByText("Alpha"));
    expect(screen.queryByRole("textbox")).toBeNull();
  });

  it("leads the frontmatter properties rather than following them", () => {
    const { container } = render(
      <NoteProperties
        properties={{ title: "Home" }}
        vaultName="Alpha"
        collapsed={false}
        onToggleCollapsed={() => {}}
        onTagSelect={() => {}}
      />,
    );

    const labels = Array.from(container.querySelectorAll("dt")).map(
      (dt) => dt.textContent,
    );
    expect(labels).toEqual(["Vault", "title"]);
  });
});
