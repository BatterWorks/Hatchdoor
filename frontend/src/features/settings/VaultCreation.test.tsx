import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";

import { apiFetch } from "../../api/api";
import { HelpContext } from "../help/useHelp";
import type { HomeFolders } from "../signing-in";
import { VaultCreationDialog } from "./VaultCreation";

vi.mock("../../api/api", () => ({ apiFetch: vi.fn() }));
const mockedApiFetch = vi.mocked(apiFetch);

const READY: HomeFolders = { ready: true };
const NOT_READY: HomeFolders = {
  ready: false,
  to_add: { volume: "- ./people:/data/people" },
};

/** As an admin opens it where there are no home folders yet: it starts from a
 * folder on the server. */
const FolderDialog = (
  props: Pick<
    Parameters<typeof VaultCreationDialog>[0],
    "onClose" | "onCreated"
  >,
) => (
  <VaultCreationDialog
    {...props}
    isAdmin
    homeFolders={NOT_READY}
    otherAdmins={[]}
  />
);

const json = (body: unknown, init?: ResponseInit) =>
  new Response(JSON.stringify(body), {
    headers: { "content-type": "application/json" },
    ...init,
  });

/** The Vault mount as `GET /api/v1/folders` lists it (#430). */
const MOUNT_LISTING = {
  root: "/data/vault",
  root_found: true,
  path: "",
  markdown: { count: 12, at_least: false },
  vault: null,
  folders: [
    {
      name: "Journal",
      path: "Journal",
      markdown: { count: 12, at_least: false },
      vault: null,
      has_subfolders: false,
    },
  ],
  skipped_invalid_names: 0,
};

function mockRoutes(
  routes: Record<
    string,
    (init: RequestInit | undefined) => Response | Promise<Response>
  >,
) {
  // The folder picker lists the mount as soon as the dialog opens.
  const withFolders: typeof routes = {
    "/api/v1/folders": () => json(MOUNT_LISTING),
    ...routes,
  };
  mockedApiFetch.mockImplementation(async (input, init) => {
    const url = String(input);
    for (const [pattern, handler] of Object.entries(withFolders)) {
      const method = init?.method ?? "GET";
      const [patternUrl, patternMethod] = pattern.split(" ");
      if (
        (patternMethod ? patternMethod === method : method === "GET") &&
        (patternUrl === url || url.startsWith(patternUrl))
      ) {
        return handler(init);
      }
    }
    throw new Error(`Unexpected API request: ${url} ${init?.method ?? "GET"}`);
  });
}

const CREATED_VAULT = {
  vault_id: "00000000-0000-4000-8000-000000000099",
  name: "Field notes",
  enabled: true,
  source: { type: "local", path: "/notes" },
  exclude_patterns: [],
  credential_configured: false,
  activation: "active",
  local_content: "read_write",
  search: "ready",
  git: "disabled",
  watcher: "running",
  capabilities: {
    browse: true,
    search: true,
    mutate: true,
    pull: false,
    push: false,
    retry: false,
  },
};

/** The typed Folder path field, behind "Type a path instead" since the
 * folder picker became the default (#430). */
function typedPathField(): HTMLElement {
  const toggle = screen.queryByRole("button", { name: "Type a path instead" });
  if (toggle) fireEvent.click(toggle);
  return screen.getByLabelText("Folder path");
}

afterEach(() => {
  cleanup();
  vi.clearAllMocks();
});

describe("VaultCreationDialog — opening", () => {
  it("renders the name field, source-kind toggle and the four own-folder behaviours", async () => {
    mockRoutes({});
    render(<FolderDialog onClose={() => {}} onCreated={() => {}} />);

    expect(screen.getByRole("dialog", { name: "Add a Vault" })).toBeVisible();
    expect(screen.getByLabelText("Vault name")).toBeVisible();
    expect(
      screen.getByLabelText("Ignore these files and folders"),
    ).toBeVisible();
    expect(
      await screen.findByRole("button", { name: /^Journal/ }),
    ).toBeVisible();
    expect(typedPathField()).toBeVisible();
    for (const label of ["No Git", "Local history", "Pull-only", "Two-way"]) {
      expect(screen.getByRole("button", { name: label })).toBeVisible();
    }
  });
});

describe("VaultCreationDialog — exclusion patterns", () => {
  it("sends normalized exclude_patterns from the initial create request", async () => {
    let postedBody: Record<string, unknown> | null = null;
    mockRoutes({
      "/api/v1/vaults GET": () =>
        json({
          registry_revision: 5,
          collection_revision: 5,
          vaults: [],
          demo_mode: false,
        }),
      "/api/v1/vaults POST": (init) => {
        postedBody = JSON.parse(init!.body as string);
        return json(
          {
            vault: CREATED_VAULT,
            registry_revision: 6,
            collection_revision: 6,
          },
          { status: 201 },
        );
      },
    });

    render(<FolderDialog onClose={() => {}} onCreated={() => {}} />);

    fireEvent.change(screen.getByLabelText("Vault name"), {
      target: { value: "Field notes" },
    });
    fireEvent.change(typedPathField(), {
      target: { value: "/notes" },
    });
    fireEvent.change(screen.getByLabelText("Ignore these files and folders"), {
      target: { value: " node_modules , .git ,, dist " },
    });
    fireEvent.click(screen.getByRole("button", { name: "Create Vault" }));

    await vi.waitFor(() => expect(postedBody).not.toBeNull());
    expect(postedBody).toEqual({
      expected_registry_revision: 5,
      name: "Field notes",
      source: { type: "local", path: "/notes" },
      exclude_patterns: ["node_modules", ".git", "dist"],
    });
  });

  it("omits exclude_patterns entirely when the field is left empty", async () => {
    let postedBody: Record<string, unknown> | null = null;
    mockRoutes({
      "/api/v1/vaults GET": () =>
        json({
          registry_revision: 5,
          collection_revision: 5,
          vaults: [],
          demo_mode: false,
        }),
      "/api/v1/vaults POST": (init) => {
        postedBody = JSON.parse(init!.body as string);
        return json(
          {
            vault: CREATED_VAULT,
            registry_revision: 6,
            collection_revision: 6,
          },
          { status: 201 },
        );
      },
    });

    render(<FolderDialog onClose={() => {}} onCreated={() => {}} />);

    fireEvent.change(screen.getByLabelText("Vault name"), {
      target: { value: "Field notes" },
    });
    fireEvent.change(typedPathField(), {
      target: { value: "/notes" },
    });
    fireEvent.click(screen.getByRole("button", { name: "Create Vault" }));

    await vi.waitFor(() => expect(postedBody).not.toBeNull());
    expect(postedBody).not.toHaveProperty("exclude_patterns");
  });
});

describe("VaultCreationDialog — a successful local-Vault create", () => {
  it("submits the plain local source shape and hands the created Vault back", async () => {
    let postedBody: Record<string, unknown> | null = null;
    mockRoutes({
      "/api/v1/vaults GET": () =>
        json({
          registry_revision: 5,
          collection_revision: 5,
          vaults: [],
          demo_mode: false,
        }),
      "/api/v1/vaults POST": (init) => {
        postedBody = JSON.parse(init!.body as string);
        return json(
          {
            vault: CREATED_VAULT,
            registry_revision: 6,
            collection_revision: 6,
          },
          { status: 201 },
        );
      },
    });
    const onCreated = vi.fn();

    render(<FolderDialog onClose={() => {}} onCreated={onCreated} />);

    fireEvent.change(screen.getByLabelText("Vault name"), {
      target: { value: "Field notes" },
    });
    fireEvent.change(typedPathField(), {
      target: { value: "/notes" },
    });
    fireEvent.click(screen.getByRole("button", { name: "Create Vault" }));

    await vi.waitFor(() =>
      expect(onCreated).toHaveBeenCalledWith(CREATED_VAULT),
    );
    expect(postedBody).toEqual({
      expected_registry_revision: 5,
      name: "Field notes",
      source: { type: "local", path: "/notes" },
    });
  });

  it("trims a pasted folder path before sending it, same as every other field", async () => {
    let postedBody: Record<string, unknown> | null = null;
    mockRoutes({
      "/api/v1/vaults GET": () =>
        json({
          registry_revision: 5,
          collection_revision: 5,
          vaults: [],
          demo_mode: false,
        }),
      "/api/v1/vaults POST": (init) => {
        postedBody = JSON.parse(init!.body as string);
        return json(
          {
            vault: CREATED_VAULT,
            registry_revision: 6,
            collection_revision: 6,
          },
          { status: 201 },
        );
      },
    });

    render(<FolderDialog onClose={() => {}} onCreated={() => {}} />);

    fireEvent.change(screen.getByLabelText("Vault name"), {
      target: { value: "Field notes" },
    });
    fireEvent.change(typedPathField(), {
      target: { value: "  /notes  \n" },
    });
    fireEvent.click(screen.getByRole("button", { name: "Create Vault" }));

    await vi.waitFor(() => expect(postedBody).not.toBeNull());
    expect(
      (postedBody as unknown as { source: { path: string } }).source.path,
    ).toBe("/notes");
  });
});

describe("VaultCreationDialog — a folder picked from the list (#430)", () => {
  const registry = () =>
    json({
      registry_revision: 5,
      collection_revision: 5,
      vaults: [],
      demo_mode: false,
    });

  it("creates a Vault from a picked folder without typing a path", async () => {
    let postedBody: Record<string, unknown> | null = null;
    mockRoutes({
      "/api/v1/vaults GET": registry,
      "/api/v1/vaults POST": (init) => {
        postedBody = JSON.parse(init!.body as string);
        return json(
          {
            vault: CREATED_VAULT,
            registry_revision: 6,
            collection_revision: 6,
          },
          { status: 201 },
        );
      },
    });
    const onCreated = vi.fn();
    render(<FolderDialog onClose={() => {}} onCreated={onCreated} />);

    fireEvent.change(screen.getByLabelText("Vault name"), {
      target: { value: "Field notes" },
    });
    fireEvent.click(await screen.findByRole("button", { name: /^Journal/ }));
    expect(screen.getByText("/data/vault/Journal")).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "Create Vault" }));

    await vi.waitFor(() =>
      expect(onCreated).toHaveBeenCalledWith(CREATED_VAULT),
    );
    expect(postedBody).toEqual({
      expected_registry_revision: 5,
      name: "Field notes",
      source: { type: "local", path: "/data/vault/Journal" },
    });
    expect(screen.queryByLabelText("Folder path")).toBeNull();
  });

  it("creates a Vault in a folder just made in the picker, with the request unchanged (#494)", async () => {
    let folderBody: Record<string, unknown> | null = null;
    let postedBody: Record<string, unknown> | null = null;
    let submits = 0;
    mockRoutes({
      "/api/v1/folders POST": (init) => {
        folderBody = JSON.parse(init!.body as string);
        return json(
          {
            name: "Fresh",
            path: "Fresh",
            markdown: { count: 0, at_least: false },
            vault: null,
            has_subfolders: false,
          },
          { status: 201 },
        );
      },
      "/api/v1/vaults GET": registry,
      "/api/v1/vaults POST": (init) => {
        submits += 1;
        postedBody = JSON.parse(init!.body as string);
        return json(
          {
            vault: CREATED_VAULT,
            registry_revision: 6,
            collection_revision: 6,
          },
          { status: 201 },
        );
      },
    });
    const onCreated = vi.fn();
    render(<FolderDialog onClose={() => {}} onCreated={onCreated} />);

    fireEvent.change(screen.getByLabelText("Vault name"), {
      target: { value: "Field notes" },
    });
    fireEvent.click(await screen.findByRole("button", { name: /New folder/ }));
    const name = screen.getByLabelText(/Name of the new folder/);
    fireEvent.change(name, { target: { value: "Fresh" } });
    // Enter makes the folder. It must not submit the Vault form around it.
    fireEvent.keyDown(name, { key: "Enter" });

    expect(
      await screen.findByRole("button", { name: /^Fresh/ }),
    ).toHaveAttribute("aria-pressed", "true");
    expect(folderBody).toEqual({ parent: "", name: "Fresh" });
    expect(submits).toBe(0);
    expect(screen.getByText("/data/vault/Fresh")).toBeInTheDocument();

    fireEvent.click(screen.getByRole("button", { name: "Create Vault" }));
    await vi.waitFor(() =>
      expect(onCreated).toHaveBeenCalledWith(CREATED_VAULT),
    );
    expect(postedBody).toEqual({
      expected_registry_revision: 5,
      name: "Field notes",
      source: { type: "local", path: "/data/vault/Fresh" },
    });
  });

  it("asks for a folder when none was picked, without contacting the server", async () => {
    mockRoutes({});
    render(<FolderDialog onClose={() => {}} onCreated={() => {}} />);

    fireEvent.change(screen.getByLabelText("Vault name"), {
      target: { value: "Field notes" },
    });
    await screen.findByRole("button", { name: /^Journal/ });
    fireEvent.click(screen.getByRole("button", { name: "Create Vault" }));

    expect(screen.getByRole("alert")).toHaveTextContent(
      "Pick the folder that holds your notes, or type its path.",
    );
    expect(mockedApiFetch).toHaveBeenCalledTimes(1);
  });

  it("carries a picked folder into the typed field and back", async () => {
    mockRoutes({});
    render(<FolderDialog onClose={() => {}} onCreated={() => {}} />);

    fireEvent.click(await screen.findByRole("button", { name: /^Journal/ }));
    expect(typedPathField()).toHaveValue("/data/vault/Journal");

    fireEvent.click(
      screen.getByRole("button", { name: "Pick from the list instead" }),
    );
    expect(
      await screen.findByRole("button", { name: /^Journal/ }),
    ).toHaveAttribute("aria-pressed", "true");
  });
});

describe("VaultCreationDialog — a managed Git create", () => {
  it("submits a managed_git source with the chosen repository URL", async () => {
    let postedBody: Record<string, unknown> | null = null;
    mockRoutes({
      "/api/v1/vaults GET": () =>
        json({
          registry_revision: 1,
          collection_revision: 1,
          vaults: [],
          demo_mode: false,
        }),
      "/api/v1/vaults POST": (init) => {
        postedBody = JSON.parse(init!.body as string);
        return json(
          {
            vault: CREATED_VAULT,
            registry_revision: 2,
            collection_revision: 2,
          },
          { status: 201 },
        );
      },
    });

    render(<FolderDialog onClose={() => {}} onCreated={() => {}} />);

    fireEvent.change(screen.getByLabelText("Vault name"), {
      target: { value: "Clone" },
    });
    fireEvent.click(screen.getByRole("button", { name: "A Git address" }));
    fireEvent.change(screen.getByLabelText("Repository URL"), {
      target: { value: "https://example.test/repo.git" },
    });
    fireEvent.click(screen.getByRole("button", { name: "Create Vault" }));

    await vi.waitFor(() => expect(postedBody).not.toBeNull());
    expect(postedBody).toMatchObject({
      name: "Clone",
      source: {
        type: "managed_git",
        repository_url: "https://example.test/repo.git",
        mode: "pull_only",
      },
    });
  });
});

describe("VaultCreationDialog — an API failure", () => {
  it("shows the server's message and keeps the entered fields", async () => {
    mockRoutes({
      "/api/v1/vaults GET": () =>
        json({
          registry_revision: 5,
          collection_revision: 5,
          vaults: [],
          demo_mode: false,
        }),
      "/api/v1/vaults POST": () =>
        json(
          {
            code: "duplicate_vault_name",
            message: "A Vault named this already exists.",
          },
          { status: 409 },
        ),
    });
    const onCreated = vi.fn();
    const onClose = vi.fn();

    render(<FolderDialog onClose={onClose} onCreated={onCreated} />);

    fireEvent.change(screen.getByLabelText("Vault name"), {
      target: { value: "Field notes" },
    });
    fireEvent.change(typedPathField(), {
      target: { value: "/notes" },
    });
    fireEvent.click(screen.getByRole("button", { name: "Create Vault" }));

    expect(
      await screen.findByText("A Vault named this already exists."),
    ).toBeVisible();
    expect(onCreated).not.toHaveBeenCalled();
    expect(onClose).not.toHaveBeenCalled();
    expect(screen.getByLabelText("Vault name")).toHaveValue("Field notes");
    expect(screen.getByLabelText("Folder path")).toHaveValue("/notes");
  });

  it("gives a plain-language message for a registry revision conflict", async () => {
    mockRoutes({
      "/api/v1/vaults GET": () =>
        json({
          registry_revision: 5,
          collection_revision: 5,
          vaults: [],
          demo_mode: false,
        }),
      "/api/v1/vaults POST": () =>
        json(
          {
            code: "registry_revision_conflict",
            message: "expected registry revision 5, current revision is 6",
          },
          { status: 409 },
        ),
    });

    render(<FolderDialog onClose={() => {}} onCreated={() => {}} />);

    fireEvent.change(screen.getByLabelText("Vault name"), {
      target: { value: "Field notes" },
    });
    fireEvent.change(typedPathField(), {
      target: { value: "/notes" },
    });
    fireEvent.click(screen.getByRole("button", { name: "Create Vault" }));

    expect(
      await screen.findByText("This changed elsewhere just now. Try again."),
    ).toBeVisible();
  });
});

describe("VaultCreationDialog — double-submit", () => {
  it("sends only one create request when Create Vault is clicked twice rapidly", async () => {
    let postCount = 0;
    mockRoutes({
      "/api/v1/vaults GET": () =>
        json({
          registry_revision: 5,
          collection_revision: 5,
          vaults: [],
          demo_mode: false,
        }),
      "/api/v1/vaults POST": () => {
        postCount += 1;
        return json(
          {
            vault: CREATED_VAULT,
            registry_revision: 6,
            collection_revision: 6,
          },
          { status: 201 },
        );
      },
    });
    const onCreated = vi.fn();

    render(<FolderDialog onClose={() => {}} onCreated={onCreated} />);

    fireEvent.change(screen.getByLabelText("Vault name"), {
      target: { value: "Field notes" },
    });
    fireEvent.change(typedPathField(), {
      target: { value: "/notes" },
    });
    const button = screen.getByRole("button", { name: "Create Vault" });
    fireEvent.click(button);
    fireEvent.click(button);

    await vi.waitFor(() => expect(onCreated).toHaveBeenCalledTimes(1));
    expect(postCount).toBe(1);
  });
});

describe("VaultCreationDialog — sign-in validation", () => {
  it("requires an access token once Access token sign-in is chosen, without contacting the server", async () => {
    mockRoutes({
      "/api/v1/vaults GET": () =>
        json({
          registry_revision: 5,
          collection_revision: 5,
          vaults: [],
          demo_mode: false,
        }),
    });

    render(<FolderDialog onClose={() => {}} onCreated={() => {}} />);

    fireEvent.change(screen.getByLabelText("Vault name"), {
      target: { value: "Clone" },
    });
    fireEvent.change(typedPathField(), { target: { value: "/notes" } });
    fireEvent.click(screen.getByRole("button", { name: "Pull-only" }));
    fireEvent.change(screen.getByLabelText("Repository URL"), {
      target: { value: "https://example.test/repo.git" },
    });
    fireEvent.click(screen.getByRole("button", { name: "Access token" }));
    fireEvent.click(screen.getByRole("button", { name: "Create Vault" }));

    expect(
      await screen.findByText("Enter an access token, or choose No sign-in."),
    ).toBeVisible();
    expect(mockedApiFetch).not.toHaveBeenCalledWith(
      "/api/v1/vaults",
      expect.objectContaining({ method: "POST" }),
    );
  });
});

describe("VaultCreationDialog — an own-folder remote behaviour", () => {
  it("requires a repository URL for Pull-only, same as the edit flow", async () => {
    mockRoutes({
      "/api/v1/vaults GET": () =>
        json({
          registry_revision: 5,
          collection_revision: 5,
          vaults: [],
          demo_mode: false,
        }),
    });

    render(<FolderDialog onClose={() => {}} onCreated={() => {}} />);

    fireEvent.change(screen.getByLabelText("Vault name"), {
      target: { value: "Field notes" },
    });
    fireEvent.change(typedPathField(), {
      target: { value: "/notes" },
    });
    fireEvent.click(screen.getByRole("button", { name: "Pull-only" }));
    fireEvent.click(screen.getByRole("button", { name: "Create Vault" }));

    expect(
      await screen.findByText("A repository is required for this behaviour."),
    ).toBeVisible();
    expect(mockedApiFetch).not.toHaveBeenCalledWith(
      "/api/v1/vaults",
      expect.objectContaining({ method: "POST" }),
    );
  });

  it("drops a token entered for a remote behaviour once switched back to No Git", async () => {
    let postedBody: Record<string, unknown> | null = null;
    mockRoutes({
      "/api/v1/vaults GET": () =>
        json({
          registry_revision: 5,
          collection_revision: 5,
          vaults: [],
          demo_mode: false,
        }),
      "/api/v1/vaults POST": (init) => {
        postedBody = JSON.parse(init!.body as string);
        return json(
          {
            vault: CREATED_VAULT,
            registry_revision: 6,
            collection_revision: 6,
          },
          { status: 201 },
        );
      },
    });

    render(<FolderDialog onClose={() => {}} onCreated={() => {}} />);

    fireEvent.change(screen.getByLabelText("Vault name"), {
      target: { value: "Field notes" },
    });
    fireEvent.change(typedPathField(), {
      target: { value: "/notes" },
    });
    fireEvent.click(screen.getByRole("button", { name: "Pull-only" }));
    fireEvent.change(screen.getByLabelText("Repository URL"), {
      target: { value: "https://example.test/repo.git" },
    });
    fireEvent.click(screen.getByRole("button", { name: "Access token" }));
    fireEvent.change(screen.getByLabelText("Repository access token"), {
      target: { value: "secret-token" },
    });

    fireEvent.click(screen.getByRole("button", { name: "No Git" }));
    // Switching away hides the sign-in control entirely — nothing left on
    // screen to prove the token was cleared except the request that follows.
    expect(
      screen.queryByLabelText("Repository access token"),
    ).not.toBeInTheDocument();

    fireEvent.click(screen.getByRole("button", { name: "Create Vault" }));

    await vi.waitFor(() => expect(postedBody).not.toBeNull());
    expect(postedBody).toEqual({
      expected_registry_revision: 5,
      name: "Field notes",
      source: { type: "local", path: "/notes" },
    });
  });

  it("does not carry a repository URL typed for an abandoned choice back into a later one", async () => {
    render(<FolderDialog onClose={() => {}} onCreated={() => {}} />);

    fireEvent.click(screen.getByRole("button", { name: "A Git address" }));
    fireEvent.change(screen.getByLabelText("Repository URL"), {
      target: { value: "https://example.test/abandoned.git" },
    });

    fireEvent.click(
      screen.getByRole("button", { name: "A folder on this server" }),
    );
    expect(screen.queryByLabelText("Repository URL")).not.toBeInTheDocument();

    fireEvent.click(screen.getByRole("button", { name: "Pull-only" }));
    expect(screen.getByLabelText("Repository URL")).toHaveValue("");
  });
});

describe("VaultCreationDialog — keyboard (#338)", () => {
  it("starts on the name field, keeps Tab inside, and closes on Escape", () => {
    const onClose = vi.fn();
    render(<FolderDialog onClose={onClose} onCreated={() => {}} />);

    const dialog = screen.getByRole("dialog", { name: "Add a Vault" });
    const name = screen.getByLabelText("Vault name");
    expect(name).toHaveFocus();

    const create = screen.getByRole("button", { name: "Create Vault" });
    create.focus();
    fireEvent.keyDown(create, { key: "Tab" });
    expect(name).toHaveFocus();
    fireEvent.keyDown(name, { key: "Tab", shiftKey: true });
    expect(create).toHaveFocus();
    expect(dialog).toContainElement(document.activeElement as HTMLElement);

    fireEvent.keyDown(create, { key: "Escape" });
    expect(onClose).toHaveBeenCalledTimes(1);
  });
  it("closes Help first while it is open beside the dialog, and lets Tab reach it (#430)", () => {
    mockRoutes({});
    const onClose = vi.fn();
    const closeHelp = vi.fn();
    render(
      <HelpContext.Provider
        value={{ openHelp: () => {}, closeHelp, isOpen: true }}
      >
        <FolderDialog onClose={onClose} onCreated={() => {}} />
      </HelpContext.Provider>,
    );

    const create = screen.getByRole("button", { name: "Create Vault" });
    create.focus();
    fireEvent.keyDown(create, { key: "Tab" });
    expect(screen.getByLabelText("Vault name")).not.toHaveFocus();

    fireEvent.keyDown(create, { key: "Escape" });
    expect(closeHelp).toHaveBeenCalledTimes(1);
    expect(onClose).not.toHaveBeenCalled();
    expect(
      screen.getByRole("dialog", { name: "Add a Vault" }).parentElement,
    ).toHaveClass("is-beside-help");
  });
});

describe("VaultCreationDialog: home folders (#1041)", () => {
  const open = (
    given: Partial<Parameters<typeof VaultCreationDialog>[0]> = {},
  ) => {
    const sent: Record<string, unknown>[] = [];
    mockRoutes({
      "/api/v1/vaults GET": () =>
        json({
          registry_revision: 5,
          collection_revision: 5,
          vaults: [],
          demo_mode: false,
        }),
      "/api/v1/vaults POST": (init) => {
        sent.push(JSON.parse(init!.body as string));
        return json({ vault: CREATED_VAULT }, { status: 201 });
      },
    });
    render(
      <VaultCreationDialog
        onClose={() => {}}
        onCreated={() => {}}
        isAdmin={false}
        homeFolders={READY}
        otherAdmins={["nora", "ines"]}
        {...given}
      />,
    );
    return sent;
  };
  const press = (name: string) =>
    fireEvent.click(screen.getByRole("button", { name }));
  const type = (label: string, value: string) =>
    fireEvent.change(screen.getByLabelText(label), { target: { value } });
  const starts = () =>
    [
      ...screen
        .getByRole("group", { name: "Start from" })
        .querySelectorAll("button"),
    ].map((button) => button.textContent);

  it("makes a new empty Vault from a name alone", async () => {
    const sent = open();
    expect(starts()).toEqual(["A new empty Vault", "A Git address"]);
    expect(
      screen.getByText(
        "It is kept in your own folder on the server. Only you can open it until you share it.",
      ),
    ).toBeVisible();
    expect(screen.queryByLabelText("Folder path")).toBeNull();
    type("Vault name", " Garden ");
    press("Create Vault");
    await vi.waitFor(() =>
      expect(sent).toEqual([
        {
          expected_registry_revision: 5,
          name: "Garden",
          source: { type: "new_folder" },
        },
      ]),
    );
    expect(mockedApiFetch).not.toHaveBeenCalledWith("/api/v1/folders");
  });

  it("downloads one from a Git address, with a token where one is needed", async () => {
    const sent = open();
    press("A Git address");
    type("Vault name", "Garden");
    press("Create Vault");
    expect(await screen.findByRole("alert")).toHaveTextContent(
      "Enter the address of the repository.",
    );
    expect(sent).toEqual([]);

    type("Repository URL", " https://example.test/garden.git ");
    type("Access token (optional)", " secret ");
    press("Create Vault");
    await vi.waitFor(() =>
      expect(sent).toEqual([
        {
          expected_registry_revision: 5,
          name: "Garden",
          source: {
            type: "managed_git",
            repository_url: "https://example.test/garden.git",
            mode: "pull_only",
            poll_interval_secs: 86400,
          },
          https_credentials: { token: "secret" },
        },
      ]),
    );
  });

  it("offers an admin a folder on the server too", async () => {
    open({ isAdmin: true });
    expect(starts()).toEqual([
      "A new empty Vault",
      "A Git address",
      "A folder on this server",
    ]);
    press("A folder on this server");
    expect(
      await screen.findByRole("button", { name: /^Journal/ }),
    ).toBeVisible();
  });

  it("sends somebody to the admins while there is no place for home folders", () => {
    open({ homeFolders: { ready: false } });
    expect(
      screen.getByRole("dialog", { name: "Add a Vault" }),
    ).toHaveTextContent(
      "This server has no place for Vaults of your own yet. An admin can set that up: ask nora and ines.",
    );
    expect(screen.queryByLabelText("Vault name")).toBeNull();
    expect(screen.getAllByRole("button").map((b) => b.textContent)).toEqual([
      "Close",
    ]);
  });

  it("gives an admin the line that makes the place, and the rest meanwhile", async () => {
    const sent = open({ isAdmin: true, homeFolders: NOT_READY });
    press("A new empty Vault");
    expect(screen.getByText("- ./people:/data/people")).toBeVisible();
    expect(screen.getByRole("button", { name: "Create Vault" })).toBeDisabled();
    press("A Git address");
    expect(screen.queryByText("- ./people:/data/people")).toBeNull();
    expect(
      screen.getByText(
        "It is kept in Hatchdoor's state folder, because this server has no place for home folders yet. Only you can open it until you share it.",
      ),
    ).toBeVisible();
    type("Vault name", "Garden");
    type("Repository URL", "https://example.test/garden.git");
    press("Create Vault");
    await vi.waitFor(() => expect(sent).toHaveLength(1));
  });

  it("names the variable to add as well, and a Vault that is in the way", () => {
    open({
      isAdmin: true,
      homeFolders: {
        ready: false,
        to_add: {
          volume: "- ./people:/people",
          variable: "HATCHDOOR_PEOPLE_PATH: /people",
        },
      },
    });
    press("A new empty Vault");
    expect(screen.getByText("- ./people:/people")).toBeVisible();
    expect(screen.getByText("HATCHDOOR_PEOPLE_PATH: /people")).toBeVisible();
    cleanup();

    open({
      isAdmin: true,
      homeFolders: {
        ready: false,
        in_the_way: [{ vault_id: "v1", name: "Old notes" }],
      },
    });
    press("A new empty Vault");
    expect(screen.getByRole("dialog")).toHaveTextContent(
      "The Vault Old notes is where the home folders go, so nobody can have one yet. Disconnect it, or move its folder.",
    );
  });
});
