import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import type { ComponentProps } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";

import { SearchDialog, type SearchResult } from ".";
import {
  EIGHT_VAULTS,
  participantFor,
  THREE_VAULTS,
} from "../../test/fixtures/vaults";

function renderDialog(
  overrides?: Partial<ComponentProps<typeof SearchDialog>>,
) {
  const onClose = vi.fn();
  const onQueryChange = vi.fn();
  const onIncludeContentChange = vi.fn();
  const onSelect = vi.fn();
  const inputRef = { current: null };
  const props: ComponentProps<typeof SearchDialog> = {
    query: "plan",
    includeContent: false,
    loading: false,
    error: null,
    results: [],
    closeMatch: {},
    partial: false,
    missingVaultNames: [],
    participants: [],
    initialVaultFilter: undefined,
    vaults: [],
    scope: "all",
    inputRef,
    startupStatus: null,
    onRetryModelSetup: vi.fn(),
    onClose,
    onQueryChange,
    onIncludeContentChange,
    onSelect,
    ...overrides,
  };
  const view = render(<SearchDialog {...props} />);
  return { ...view, props };
}

describe("SearchDialog", () => {
  afterEach(() => {
    cleanup();
  });

  it("closes on overlay click and Escape key", () => {
    const { props, container } = renderDialog();
    const overlay = container.querySelector(".search-overlay");
    expect(overlay).toBeTruthy();

    fireEvent.click(overlay!);
    fireEvent.keyDown(overlay!, { key: "Escape" });
    expect(props.onClose).toHaveBeenCalledTimes(2);
  });

  it("shows empty-state text when query is long enough with no results", () => {
    const { getAllByText } = renderDialog({ query: "home", results: [] });
    expect(getAllByText("No matching notes.")).toHaveLength(1);
  });

  it("renders loading and error states", () => {
    renderDialog({ loading: true, error: "boom" });
    expect(screen.getByText("Searching…")).toBeInTheDocument();
    expect(screen.getByText("boom")).toBeInTheDocument();
  });

  it("highlights literal query matches and emits selection/toggle events", () => {
    const results: SearchResult[] = [
      {
        vault_id: "vault-1",
        chunk_id: 1,
        note_slug: "ab",
        note_title: "a.b",
        note_path: "Notes/a.b",
        heading_path: null,
        content: "line a.b",
        score: 0.9,
        layer: null,
        outbound_links: [],
      },
    ];
    const { props, getByRole } = renderDialog({ query: ".", results });

    expect(screen.getAllByText(".").length).toBeGreaterThan(0);
    fireEvent.click(screen.getByRole("button", { name: /a.b/ }));
    expect(props.onSelect).toHaveBeenCalledWith({
      vaultId: "vault-1",
      slug: "ab",
      query: ".",
      matchKind: "",
    });

    fireEvent.click(getByRole("button", { name: "Keyword" }));
    expect(props.onIncludeContentChange).toHaveBeenCalledWith(true);
  });

  const hit = (slug: string): SearchResult => ({
    vault_id: "vault-1",
    chunk_id: slug.length,
    note_slug: slug,
    note_title: slug,
    note_path: `Notes/${slug}`,
    heading_path: null,
    content: `plan in ${slug}`,
    score: 0.9,
    layer: null,
    outbound_links: [],
  });

  it("opens the first result on Enter in the search field (#844)", () => {
    const { props } = renderDialog({
      results: [hit("first"), hit("second")],
    });

    fireEvent.keyDown(screen.getByPlaceholderText("Search notes…"), {
      key: "Enter",
    });

    expect(props.onSelect).toHaveBeenCalledTimes(1);
    expect(props.onSelect).toHaveBeenCalledWith(
      expect.objectContaining({ slug: "first" }),
    );
  });

  it("does not open a result on Enter while a search is still running", () => {
    const { props } = renderDialog({
      loading: true,
      results: [hit("stale")],
    });

    fireEvent.keyDown(screen.getByPlaceholderText("Search notes…"), {
      key: "Enter",
    });

    expect(props.onSelect).not.toHaveBeenCalled();
  });
});

function resultFor(
  vaultId: string,
  overrides: Partial<SearchResult> = {},
): SearchResult {
  return {
    vault_id: vaultId,
    chunk_id: 1,
    note_slug: "plan",
    note_title: "Plan",
    note_path: "Projects/Plan",
    heading_path: null,
    content: "Plan body text",
    score: 0.9,
    layer: null,
    outbound_links: [],
    ...overrides,
  };
}

describe("SearchDialog Vault provenance (#140)", () => {
  afterEach(cleanup);

  /** The prefix on a result row, which a Vault's name in the facet rail or
   * the Scope select must never be mistaken for. */
  function resultPrefixes(): string[] {
    return Array.from(
      document.querySelectorAll(".search-results .path-vault"),
    ).map((el) => el.textContent?.replace("·", "") ?? "");
  }

  it("shows the Vault prefix when the filter is on all results and more than one Vault is enabled", () => {
    renderDialog({
      results: [resultFor(THREE_VAULTS[1].vault_id)],
      vaults: THREE_VAULTS,
      scope: "all",
    });

    expect(resultPrefixes()).toEqual(["Beta"]);
  });

  it("hides the Vault prefix while the filter sits on the one Vault the scope named", () => {
    renderDialog({
      results: [resultFor(THREE_VAULTS[1].vault_id)],
      vaults: THREE_VAULTS,
      scope: THREE_VAULTS[1].vault_id,
    });

    expect(resultPrefixes()).toEqual([]);
  });

  it("hides the Vault prefix at one enabled Vault", () => {
    renderDialog({
      results: [resultFor(THREE_VAULTS[0].vault_id)],
      vaults: [THREE_VAULTS[0]],
      scope: "all",
    });

    expect(screen.queryByText("Alpha")).not.toBeInTheDocument();
  });

  it("renders the prefix as inert markup, not a nested click target", () => {
    renderDialog({
      results: [resultFor(THREE_VAULTS[1].vault_id)],
      vaults: THREE_VAULTS,
      scope: "all",
    });

    const prefix = document.querySelector(".search-results .path-vault");
    expect(prefix?.tagName).toBe("SPAN");
    expect(prefix?.closest("button")).not.toBeNull();
    expect(prefix?.querySelector("button, a")).toBeNull();
  });

  it("keeps the path in its own eliding span, separate from the prefix", () => {
    const { container } = renderDialog({
      results: [resultFor(THREE_VAULTS[1].vault_id)],
      vaults: THREE_VAULTS,
      scope: "all",
    });

    const pathText = container.querySelector(".result-path-text");
    expect(pathText).toBeInTheDocument();
    expect(pathText?.textContent).toBe("Projects/Plan.md");
    expect(pathText?.closest(".path-vault")).toBeNull();
  });
});

describe("SearchDialog tells the truth about a partial read (#141)", () => {
  afterEach(cleanup);

  it("names only the missing Vaults in a trailing warn-ink line, at three Vaults, without changing ranking", () => {
    const missing = [THREE_VAULTS[2].name];
    const { container } = renderDialog({
      results: [resultFor(THREE_VAULTS[0].vault_id)],
      vaults: THREE_VAULTS,
      partial: true,
      missingVaultNames: missing,
    });

    const line = screen.getByText(`${missing[0]} did not answer.`);
    expect(line).toHaveClass("search-partial");
    // The result itself is still there, in the API's own ranking.
    expect(container.querySelector(".search-result--primary")).not.toBeNull();
  });

  it("names every missing Vault in a trailing line, at eight Vaults", () => {
    const missing = EIGHT_VAULTS.slice(6).map((vault) => vault.name);
    renderDialog({
      results: [resultFor(EIGHT_VAULTS[0].vault_id)],
      vaults: EIGHT_VAULTS,
      partial: true,
      missingVaultNames: missing,
    });

    expect(
      screen.getByText(`${missing[0]} and ${missing[1]} did not answer.`),
    ).toBeInTheDocument();
  });

  it("replaces 'No matching notes' with the documented error block when nothing is usable", () => {
    const missing = [THREE_VAULTS[0].name, THREE_VAULTS[1].name];
    const { container } = renderDialog({
      results: [],
      partial: true,
      missingVaultNames: missing,
    });

    expect(screen.queryByText("No matching notes.")).not.toBeInTheDocument();
    expect(container.querySelector(".state-block.error")).not.toBeNull();
    expect(screen.getByText("Nothing Found")).toBeInTheDocument();
    expect(
      screen.getByText(
        `No note matched in the Vaults that answered. ${missing[0]} and ${missing[1]} did not answer.`,
      ),
    ).toBeInTheDocument();
  });

  // A stale Vault answered from its previous index generation and its rows
  // are on screen; its own status line says "stale" (#585).
  const STALE_ONLY = [
    participantFor(THREE_VAULTS[0]),
    participantFor(THREE_VAULTS[1], "stale"),
  ];

  it("shows the plain 'No matching notes' state when the only non-fresh Vault is stale", () => {
    const { container } = renderDialog({
      results: [],
      vaults: THREE_VAULTS,
      participants: STALE_ONLY,
      partial: true,
      missingVaultNames: [],
    });

    expect(container.querySelector(".state-block.error")).toBeNull();
    expect(screen.queryByText("Nothing Found")).not.toBeInTheDocument();
    expect(screen.getByText("No matching notes.")).toBeInTheDocument();
  });

  it("adds no trailing partial line under results when the only non-fresh Vault is stale", () => {
    const { container } = renderDialog({
      results: [resultFor(THREE_VAULTS[0].vault_id)],
      vaults: THREE_VAULTS,
      participants: STALE_ONLY,
      partial: true,
      missingVaultNames: [],
    });

    expect(container.querySelector(".search-result--primary")).not.toBeNull();
    expect(container.querySelector(".search-partial")).toBeNull();
  });

  it("shows the plain 'No matching notes' state, not the error block, when the read is not partial", () => {
    const { container } = renderDialog({ results: [], partial: false });

    expect(container.querySelector(".state-block.error")).toBeNull();
    expect(screen.getByText("No matching notes.")).toBeInTheDocument();
  });
});

const [ALPHA, BETA, GAMMA] = THREE_VAULTS;

/** Alpha contributed two results, Beta answered fresh with none, Gamma did
 * not answer at all — the three facet states #144 must render. */
const FACET_RESULTS: SearchResult[] = [
  resultFor(ALPHA.vault_id, { note_slug: "one", note_title: "One" }),
  resultFor(ALPHA.vault_id, { note_slug: "two", note_title: "Two" }),
];
const FACET_PARTICIPANTS = [
  participantFor(ALPHA, "fresh"),
  participantFor(BETA, "fresh"),
  participantFor(GAMMA, "unavailable"),
];

describe("SearchDialog's own Vault filter — never the browsing scope (#144)", () => {
  afterEach(cleanup);

  it("never exposes a way to change the browsing scope — the click handlers touch only local state", () => {
    const { props } = renderDialog({
      results: FACET_RESULTS,
      participants: FACET_PARTICIPANTS,
      vaults: THREE_VAULTS,
      scope: "all",
    });

    fireEvent.click(screen.getByRole("button", { name: /^Alpha/ }));
    fireEvent.click(screen.getByRole("button", { name: /^Beta/ }));
    fireEvent.click(screen.getByRole("button", { name: /All results/ }));

    // The component receives no scope-changing prop at all; picking a facet
    // can only have touched the callbacks it was actually given, and none
    // of those is one.
    expect(props.onQueryChange).not.toHaveBeenCalled();
    expect(props.onIncludeContentChange).not.toHaveBeenCalled();
    expect(props.onClose).not.toHaveBeenCalled();
    expect(props.onSelect).not.toHaveBeenCalled();
  });

  it("lists every reached Vault in Vault-management order, with All results permanent and first", () => {
    renderDialog({
      results: FACET_RESULTS,
      participants: FACET_PARTICIPANTS,
      vaults: THREE_VAULTS,
      scope: "all",
    });

    const rail = document.querySelector(".search-facet-rail");
    const labels = Array.from(
      rail?.querySelectorAll(".search-facet-label") ?? [],
    ).map((el) => el.textContent);
    expect(labels).toEqual(["All results", "Alpha", "Beta", "Gamma"]);
  });

  it("shows the contributed count for All results and for a Vault with matches", () => {
    renderDialog({
      results: FACET_RESULTS,
      participants: FACET_PARTICIPANTS,
      vaults: THREE_VAULTS,
      scope: "all",
    });

    const all = screen.getByRole("button", { name: /All results/ });
    expect(all).toHaveClass("is-selected");
    expect(all.querySelector(".side-count")).toHaveTextContent("2");

    const alpha = screen.getByRole("button", { name: /^Alpha/ });
    expect(alpha.querySelector(".side-count")).toHaveTextContent("2");
  });

  it("shows 0, inert, for a Vault that answered with nothing — and it stays selectable", () => {
    renderDialog({
      results: FACET_RESULTS,
      participants: FACET_PARTICIPANTS,
      vaults: THREE_VAULTS,
      scope: "all",
    });

    const beta = screen.getByRole("button", { name: /^Beta/ });
    expect(beta.querySelector(".side-count")).toHaveTextContent("0");
    expect(beta).not.toHaveAttribute("aria-disabled", "true");

    fireEvent.click(beta);
    expect(beta).toHaveClass("is-selected");
  });

  it("shows 'no answer' in error ink for a Vault that did not answer, and refuses the click", () => {
    renderDialog({
      results: FACET_RESULTS,
      participants: FACET_PARTICIPANTS,
      vaults: THREE_VAULTS,
      scope: "all",
    });

    const gamma = screen.getByRole("button", { name: /^Gamma/ });
    expect(gamma).toHaveAttribute("aria-disabled", "true");
    const word = gamma.querySelector(".vault-slot-condition");
    expect(word).toHaveTextContent("no answer");
    expect(word).toHaveClass("vault-tier-warn");

    fireEvent.click(gamma);
    expect(gamma).not.toHaveClass("is-selected");
  });

  it("filters the visible results without changing their order or re-fetching", () => {
    renderDialog({
      results: [
        ...FACET_RESULTS,
        resultFor(GAMMA.vault_id, { note_slug: "three", note_title: "Three" }),
      ],
      participants: [
        participantFor(ALPHA, "fresh"),
        participantFor(BETA, "fresh"),
        participantFor(GAMMA, "fresh"),
      ],
      vaults: THREE_VAULTS,
      scope: "all",
    });

    const titlesBefore = screen
      .getAllByText(/^(One|Two|Three)$/)
      .map((el) => el.textContent);
    expect(titlesBefore).toEqual(["One", "Two", "Three"]);

    fireEvent.click(screen.getByRole("button", { name: /^Alpha/ }));

    expect(screen.getByText("One")).toBeInTheDocument();
    expect(screen.getByText("Two")).toBeInTheDocument();
    expect(screen.queryByText("Three")).not.toBeInTheDocument();
  });

  it("shows a plain message, not the partial error block, when the filter narrows to nothing", () => {
    renderDialog({
      results: FACET_RESULTS,
      participants: FACET_PARTICIPANTS,
      vaults: THREE_VAULTS,
      scope: "all",
    });

    fireEvent.click(screen.getByRole("button", { name: /^Beta/ }));

    expect(screen.getByText("No results in Beta.")).toBeInTheDocument();
    expect(document.querySelector(".state-block.error")).toBeNull();
    expect(screen.queryByText("One")).not.toBeInTheDocument();
  });

  it("stays on screen when the browsing scope is narrowed, opened on that Vault", () => {
    renderDialog({
      results: FACET_RESULTS,
      participants: FACET_PARTICIPANTS,
      vaults: THREE_VAULTS,
      scope: ALPHA.vault_id,
    });

    expect(document.querySelector(".search-facet-rail")).not.toBeNull();
    expect(screen.getByRole("button", { name: /^Alpha/ })).toHaveClass(
      "is-selected",
    );
    expect(screen.getByRole("button", { name: /All results/ })).not.toHaveClass(
      "is-selected",
    );
  });

  it("lets a narrowed reader widen back to every Vault without leaving the dialog", () => {
    renderDialog({
      results: FACET_RESULTS,
      participants: FACET_PARTICIPANTS,
      vaults: THREE_VAULTS,
      scope: BETA.vault_id,
    });

    // Beta answered fresh with nothing, which is exactly the moment the old
    // hidden rail read as "your query matched nowhere".
    expect(screen.getByText("No results in Beta.")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: /^Alpha/ })).toHaveTextContent(
      "2",
    );

    fireEvent.click(screen.getByRole("button", { name: /All results/ }));

    expect(screen.getByText("One")).toBeInTheDocument();
    expect(screen.getByText("Two")).toBeInTheDocument();
  });

  it("names every Vault before a search has run, with no counts to claim", () => {
    renderDialog({
      query: "p",
      results: [],
      participants: [],
      vaults: THREE_VAULTS,
      scope: BETA.vault_id,
    });

    const rail = document.querySelector(".search-facet-rail");
    const labels = Array.from(
      rail?.querySelectorAll(".search-facet-label") ?? [],
    ).map((el) => el.textContent);
    expect(labels).toEqual(["All results", "Alpha", "Beta", "Gamma"]);
    expect(rail?.querySelectorAll(".side-count")).toHaveLength(0);
    expect(screen.getByRole("button", { name: /^Beta/ })).toHaveClass(
      "is-selected",
    );
  });

  it("falls back to All results when the browsing scope names a Vault that is gone", () => {
    // `useVaultScope` reconciles the scope only once discovery has answered,
    // so a Vault disabled since it was last browsed can still hand the dialog
    // an id that no row can match.
    renderDialog({
      results: FACET_RESULTS,
      participants: FACET_PARTICIPANTS,
      vaults: THREE_VAULTS,
      scope: "vault-disabled-last-week",
    });

    expect(screen.getByRole("button", { name: /All results/ })).toHaveClass(
      "is-selected",
    );
    expect(screen.getByText("One")).toBeInTheDocument();
    expect(screen.queryByText(/No results in/)).not.toBeInTheDocument();
  });

  it("does not claim a Vault has no results when it never answered", () => {
    // Gamma is `unavailable` in FACET_PARTICIPANTS, and the browsing scope
    // can seed the filter onto it even though the rail refuses the click.
    // "No results in Gamma" would be exactly #141's lie.
    renderDialog({
      results: FACET_RESULTS,
      participants: FACET_PARTICIPANTS,
      partial: true,
      missingVaultNames: [GAMMA.name],
      vaults: THREE_VAULTS,
      scope: GAMMA.vault_id,
    });

    expect(screen.queryByText("No results in Gamma.")).not.toBeInTheDocument();
    expect(screen.getByRole("button", { name: /^Gamma/ })).toHaveTextContent(
      "no answer",
    );
    expect(
      screen.getByText(/Gamma/, { selector: ".search-partial" }),
    ).toBeInTheDocument();
  });

  it("still lets a tag tap override the scope's own pre-selection", () => {
    renderDialog({
      results: FACET_RESULTS,
      participants: FACET_PARTICIPANTS,
      vaults: THREE_VAULTS,
      scope: BETA.vault_id,
      initialVaultFilter: ALPHA.vault_id,
    });

    expect(screen.getByRole("button", { name: /^Alpha/ })).toHaveClass(
      "is-selected",
    );
  });

  it("is absent at one enabled Vault", () => {
    renderDialog({
      results: [resultFor(ALPHA.vault_id)],
      participants: [participantFor(ALPHA, "fresh")],
      vaults: [ALPHA],
      scope: "all",
    });

    expect(document.querySelector(".search-facet-rail")).toBeNull();
  });

  it("pre-selects the facet a tag tap named, via initialVaultFilter", () => {
    renderDialog({
      results: FACET_RESULTS,
      participants: FACET_PARTICIPANTS,
      vaults: THREE_VAULTS,
      scope: "all",
      initialVaultFilter: ALPHA.vault_id,
    });

    expect(screen.getByRole("button", { name: /^Alpha/ })).toHaveClass(
      "is-selected",
    );
    expect(screen.queryByText("Two")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: /All results/ })).not.toHaveClass(
      "is-selected",
    );
  });

  it("starts fresh at All results on a later, unrelated open — the filter does not survive remounting", () => {
    const first = renderDialog({
      results: FACET_RESULTS,
      participants: FACET_PARTICIPANTS,
      vaults: THREE_VAULTS,
      scope: "all",
    });
    fireEvent.click(screen.getByRole("button", { name: /^Alpha/ }));
    expect(screen.getByRole("button", { name: /^Alpha/ })).toHaveClass(
      "is-selected",
    );
    first.unmount();

    renderDialog({
      results: FACET_RESULTS,
      participants: FACET_PARTICIPANTS,
      vaults: THREE_VAULTS,
      scope: "all",
    });

    expect(screen.getByRole("button", { name: /All results/ })).toHaveClass(
      "is-selected",
    );
  });
});

describe("SearchDialog's mobile field strip (#144)", () => {
  afterEach(cleanup);

  it("offers Scope as a native select, sharing state with the desktop rail", () => {
    renderDialog({
      results: FACET_RESULTS,
      participants: FACET_PARTICIPANTS,
      vaults: THREE_VAULTS,
      scope: "all",
    });

    const scopeSelect = screen.getByLabelText("Scope") as HTMLSelectElement;
    fireEvent.change(scopeSelect, { target: { value: ALPHA.vault_id } });

    expect(screen.getByRole("button", { name: /^Alpha/ })).toHaveClass(
      "is-selected",
    );
  });

  it("disables the option for a Vault that did not answer", () => {
    renderDialog({
      results: FACET_RESULTS,
      participants: FACET_PARTICIPANTS,
      vaults: THREE_VAULTS,
      scope: "all",
    });

    const option = screen.getByRole("option", {
      name: "Gamma (no answer)",
    }) as HTMLOptionElement;
    expect(option.disabled).toBe(true);
  });

  it("omits the Scope field at one enabled Vault, but keeps Mode", () => {
    renderDialog({
      results: [],
      participants: [],
      vaults: [ALPHA],
      scope: "all",
    });

    expect(screen.queryByLabelText("Scope")).not.toBeInTheDocument();
    expect(screen.getByRole("group", { name: "Mode" })).toBeInTheDocument();
  });

  it("keeps the Scope field even when the browsing scope is narrowed", () => {
    renderDialog({
      results: FACET_RESULTS,
      participants: FACET_PARTICIPANTS,
      vaults: THREE_VAULTS,
      scope: ALPHA.vault_id,
    });

    expect(screen.getByLabelText("Scope")).toBeInTheDocument();
  });

  it("switches mode through one segmented control at every width (#530)", () => {
    const { props } = renderDialog({ includeContent: false });

    expect(screen.getByRole("button", { name: "Semantic" })).toHaveAttribute(
      "aria-pressed",
      "true",
    );
    fireEvent.click(screen.getByRole("button", { name: "Keyword" }));

    expect(props.onIncludeContentChange).toHaveBeenCalledExactlyOnceWith(true);
  });
});

describe("SearchDialog says when nothing is close (#846)", () => {
  afterEach(cleanup);

  const LINE = "No close match. These are the nearest notes.";
  const [first, second, third] = THREE_VAULTS.map((vault) => vault.vault_id);
  const answer = {
    results: FACET_RESULTS,
    participants: THREE_VAULTS.map((vault) => participantFor(vault, "fresh")),
    vaults: THREE_VAULTS,
  };
  const nowhere = { [first]: false, [second]: false, [third]: false };

  it("shows the line above every result, in a region screen readers watch", () => {
    const { container } = renderDialog({ ...answer, closeMatch: nowhere });

    const line = screen.getByText(LINE);
    expect(line.closest('[aria-live="polite"]')).not.toBeNull();
    const list = container.querySelector(".search-results")!;
    expect(
      line.compareDocumentPosition(list) & Node.DOCUMENT_POSITION_FOLLOWING,
    ).toBeTruthy();
    expect(screen.getByText("One")).toBeVisible();
  });

  it("keeps the watched region on screen before there is a line to say", () => {
    const { container } = renderDialog(answer);
    expect(
      container.querySelector('[aria-live="polite"]'),
    ).toBeEmptyDOMElement();
  });

  it("stays quiet when any Vault in view has a close match", () => {
    renderDialog({ ...answer, closeMatch: { ...nowhere, [second]: true } });
    expect(screen.queryByText(LINE)).not.toBeInTheDocument();
  });

  it("stays quiet when a Vault was not compared, and when none was", () => {
    const { rerender, props } = renderDialog({
      ...answer,
      closeMatch: { [first]: false, [second]: false },
    });
    expect(screen.queryByText(LINE)).not.toBeInTheDocument();

    rerender(<SearchDialog {...props} closeMatch={{}} />);
    expect(screen.queryByText(LINE)).not.toBeInTheDocument();
  });

  it("follows the dialog's own Vault filter", () => {
    const withResults = FACET_RESULTS[0].vault_id;
    renderDialog({
      ...answer,
      scope: withResults,
      closeMatch: { ...nowhere, [third]: true, [withResults]: false },
    });
    expect(screen.getByText(LINE)).toBeInTheDocument();

    fireEvent.click(screen.getByRole("button", { name: /^All results/ }));
    expect(screen.queryByText(LINE)).not.toBeInTheDocument();
  });

  it("says nothing over an empty list", () => {
    renderDialog({ ...answer, results: [], closeMatch: nowhere });
    expect(screen.queryByText(LINE)).not.toBeInTheDocument();
    expect(screen.getByText("No matching notes.")).toBeInTheDocument();
  });
});

describe("SearchDialog surfaces the shrunk startup gate's state (#150)", () => {
  afterEach(cleanup);

  it("shows a progress line during a first index, with the current percentage, never an error block (#530)", () => {
    renderDialog({
      startupStatus: { state: "indexing", percent: 42 } as never,
    });

    expect(screen.getByRole("status")).toHaveTextContent(
      "Semantic search is still indexing, 42% done. Keyword search answers now; switch to it for exact words.",
    );
    expect(screen.queryByText("Could Not Load")).not.toBeInTheDocument();
    expect(screen.queryByText("No matching notes.")).not.toBeInTheDocument();
  });

  it("shows the progress line during scanning with no percentage yet", () => {
    renderDialog({ startupStatus: { state: "scanning" } });

    expect(screen.getByRole("status")).toHaveTextContent(
      "Search is still scanning your notes. Results fill in as it goes.",
    );
    expect(screen.queryByText("Could Not Load")).not.toBeInTheDocument();
  });

  it("keeps Keyword results on screen under the progress line while indexing (#530)", () => {
    renderDialog({
      includeContent: true,
      results: FACET_RESULTS,
      participants: FACET_PARTICIPANTS,
      vaults: THREE_VAULTS,
      startupStatus: { state: "indexing", percent: 41 } as never,
    });

    expect(screen.getByRole("status")).toHaveTextContent(
      "Keyword search answers now.",
    );
    expect(screen.getByText("One")).toBeVisible();
    expect(screen.queryByText("Could Not Load")).not.toBeInTheDocument();
  });

  it("lets Keyword say 'No matching notes' while indexing, since its index is complete", () => {
    renderDialog({
      includeContent: true,
      query: "plan",
      results: [],
      startupStatus: { state: "indexing", percent: 41 } as never,
    });

    expect(screen.getByText("No matching notes.")).toBeVisible();
  });

  it("keeps the query input enabled and typable during a first index", () => {
    const { props } = renderDialog({
      startupStatus: { state: "indexing", percent: 10 } as never,
    });

    const input = screen.getByPlaceholderText("Search notes…");
    expect(input).not.toBeDisabled();
    fireEvent.change(input, { target: { value: "plan b" } });
    expect(props.onQueryChange).toHaveBeenCalledWith("plan b");
  });

  it("shows the failed-model reason and a retry action instead of the ordinary empty state", () => {
    const { props } = renderDialog({
      query: "",
      startupStatus: {
        state: "failed",
        message: "The search model could not be downloaded or loaded.",
      },
    });

    expect(screen.getByText("Could Not Load")).toBeVisible();
    expect(
      screen.getByText("The search model could not be downloaded or loaded."),
    ).toBeVisible();

    fireEvent.click(screen.getByRole("button", { name: "Retry setup" }));
    expect(props.onRetryModelSetup).toHaveBeenCalledTimes(1);
    expect(screen.queryByRole("alert")).not.toBeInTheDocument();
  });

  it("shows why a retry did not start, as an alert under the retry action (#642)", () => {
    renderDialog({
      query: "",
      startupStatus: { state: "failed", message: "The download stalled." },
      modelSetupError:
        "Could not reach Hatchdoor. Check the connection and try again.",
    });

    expect(screen.getByRole("alert")).toHaveTextContent(
      "Could not reach Hatchdoor. Check the connection and try again.",
    );
    expect(screen.getByRole("button", { name: "Retry setup" })).toBeVisible();
  });

  it("gives a demo visitor a neutral sentence and no retry for a failed model (#339)", () => {
    const operatorCopy =
      "The search model could not be downloaded or loaded. Check the Hatchdoor logs, then retry setup.";
    renderDialog({
      query: "plan",
      demoMode: true,
      startupStatus: { state: "failed", message: operatorCopy },
    });

    expect(
      screen.getByText("Search is unavailable on this demo right now."),
    ).toBeVisible();
    expect(screen.queryByText(operatorCopy)).not.toBeInTheDocument();
    expect(
      screen.queryByRole("button", { name: "Retry setup" }),
    ).not.toBeInTheDocument();
    expect(screen.queryByText("No matching notes.")).not.toBeInTheDocument();
  });

  it("offers no retry to someone the server refuses it", () => {
    renderDialog({
      query: "plan",
      onRetryModelSetup: null,
      startupStatus: { state: "failed", message: "It did not load." },
    });

    expect(screen.getByText("It did not load.")).toBeVisible();
    expect(
      screen.queryByRole("button", { name: "Retry setup" }),
    ).not.toBeInTheDocument();
  });

  it("says the model is downloading rather than 'No matching notes' (#339)", () => {
    renderDialog({
      query: "plan",
      startupStatus: { state: "downloading", percent: 55 },
    });

    expect(
      screen.getByText(/Downloading the search model \(55%\)/),
    ).toBeVisible();
    expect(screen.queryByText("No matching notes.")).not.toBeInTheDocument();
  });

  it("says a model choice is pending rather than 'No matching notes' (#339)", () => {
    renderDialog({ query: "plan", startupStatus: { state: "terms_required" } });

    expect(
      screen.getByText(/waiting for a search model to be chosen/),
    ).toBeVisible();
    expect(screen.queryByText("No matching notes.")).not.toBeInTheDocument();
  });

  it("does not show a work-in-flight or failed block once the gate has stepped aside", () => {
    renderDialog({ startupStatus: { state: "ready" } });

    expect(screen.queryByText("Could Not Load")).not.toBeInTheDocument();
  });
});

describe("SearchDialog keeps keyboard focus and its filter honest (#334)", () => {
  afterEach(() => {
    cleanup();
    document.getElementById("search-dialog-test-css")?.remove();
  });

  it("wraps Tab from the last visible control back to the first when the result list is empty at one Vault", () => {
    // The desktop stylesheet hides the phone field strip; its Mode select is
    // still in the DOM and used to be taken as the last stop.
    const style = document.createElement("style");
    style.id = "search-dialog-test-css";
    style.textContent = ".search-field-strip { display: none; }";
    document.head.appendChild(style);

    renderDialog({ vaults: [ALPHA], results: [], query: "plan" });

    const lastControl = screen.getByRole("button", { name: "Keyword" });
    lastControl.focus();
    fireEvent.keyDown(lastControl, { key: "Tab" });
    expect(document.activeElement).toBe(
      screen.getByRole("button", { name: "Close" }),
    );

    screen.getByRole("button", { name: "Close" }).focus();
    fireEvent.keyDown(document.activeElement!, { key: "Tab", shiftKey: true });
    expect(document.activeElement).toBe(lastControl);
  });

  it("drops a filter on a Vault that has left the collection since the dialog opened", () => {
    const withBeta: SearchResult[] = [
      ...FACET_RESULTS,
      resultFor(BETA.vault_id, { note_slug: "three", note_title: "Three" }),
    ];
    const { props, rerender } = renderDialog({
      results: withBeta,
      participants: FACET_PARTICIPANTS,
      vaults: THREE_VAULTS,
      scope: BETA.vault_id,
    });
    expect(screen.queryByText("One")).not.toBeInTheDocument();

    rerender(<SearchDialog {...props} vaults={[ALPHA, GAMMA]} />);

    expect(screen.getByRole("button", { name: /All results/ })).toHaveClass(
      "is-selected",
    );
    expect((screen.getByLabelText("Scope") as HTMLSelectElement).value).toBe(
      "all",
    );
    expect(screen.getByText("One")).toBeInTheDocument();
    expect(screen.queryByText(/No results in/)).not.toBeInTheDocument();
  });
});

describe("SearchDialog result rows read cleanly (#530)", () => {
  afterEach(cleanup);

  const row = (over: Partial<SearchResult>): SearchResult =>
    resultFor("vault-1", {
      note_slug: "homelab",
      note_title: "Homelab",
      note_path: "30-areas/Homelab",
      content: "",
      ...over,
    });

  it("strips wikilink brackets, fenced code and frontmatter from the snippet", () => {
    renderDialog({
      query: "fleet",
      results: [
        row({
          content:
            "---\ntags: [x]\n---\nThe fleet is in [[Homelab Atlas]] and [[RackGate|the gate]].\n```mermaid\ngraph LR; A-->B\n```\nMore text.",
        }),
      ],
    });

    const snippet = document.querySelector(".result-snippet");
    expect(snippet).toHaveTextContent(
      "The fleet is in Homelab Atlas and the gate. More text.",
    );
    expect(snippet?.textContent).not.toContain("[[");
    expect(snippet?.textContent).not.toContain("graph LR");
    expect(snippet?.textContent).not.toContain("tags:");
  });

  it("drops a tilde block and a block that shows another block (#668)", () => {
    renderDialog({
      query: "fleet",
      results: [
        row({ content: "Before the fleet.\n~~~bash\nnpm ci\n~~~\nAfter." }),
        row({
          chunk_id: 2,
          note_slug: "atlas",
          note_title: "Atlas",
          content:
            "Before the fleet.\n````markdown\n```js\n# not a heading either\nconsole.log(1)\n```\n````\nAfter.",
        }),
      ],
    });

    const snippets = Array.from(
      document.querySelectorAll(".result-snippet"),
    ).map((el) => el.textContent ?? "");
    expect(snippets).toHaveLength(2);
    for (const snippet of snippets) {
      expect(snippet.replace(/\s+/g, " ")).toBe("Before the fleet. After.");
    }
  });

  it("drops a block in a list item or a callout and keeps inline code's words", () => {
    renderDialog({
      query: "fleet",
      results: [
        row({
          content:
            "The fleet:\n- Run:\n- ```js\n  console.log(1)\n  ```\n> [!note]\n> ~~~bash\n> npm ci\n> ~~~\nRun ```npm i``` now.",
        }),
      ],
    });

    const snippet = document.querySelector(".result-snippet")?.textContent;
    expect(snippet?.replace(/\s+/g, " ")).toBe(
      "The fleet: Run: > [!note] Run npm i now.",
    );
  });

  it("keeps a line indented four spaces or by a tab, as the backend does", () => {
    renderDialog({
      query: "fleet",
      results: [
        row({ content: "The fleet.\n    ```\nkept one\n\t~~~\nkept two" }),
      ],
    });

    const snippet = document.querySelector(".result-snippet")?.textContent;
    expect(snippet).toContain("kept one");
    expect(snippet).toContain("kept two");
  });

  it("cuts an unterminated block to the end of the snippet", () => {
    renderDialog({
      query: "fleet",
      results: [row({ content: "The fleet.\n```sh\nrm -rf cache" })],
    });

    expect(document.querySelector(".result-snippet")?.textContent).toBe(
      "The fleet.",
    );
  });

  it("drops comments from the snippet but keeps code that looks like one (#573)", () => {
    renderDialog({
      query: "fleet",
      results: [
        row({
          content:
            "The fleet %%hidden%% sails <!-- hidden -->on. Type `%%x%%` to comment.",
        }),
      ],
    });

    const snippet = document.querySelector(".result-snippet");
    expect(snippet).toHaveTextContent(
      "The fleet sails on. Type %%x%% to comment.",
    );
    expect(snippet?.textContent).not.toContain("hidden");
  });

  it("shows a highlight's words without its equals signs (#572)", () => {
    renderDialog({
      query: "fleet",
      results: [
        row({
          content: "The ==fleet sails== on, and finished == null stays.",
        }),
      ],
    });

    const snippet = document.querySelector(".result-snippet");
    expect(snippet).toHaveTextContent(
      "The fleet sails on, and finished == null stays.",
    );
    expect(snippet?.querySelector("mark:not(.search-match)")).toBeNull();
  });

  it("drops a highlight's colour emoji with its signs (#577)", () => {
    renderDialog({
      query: "fleet",
      results: [
        row({
          content: "The ==🔴fleet sails== on past ==🟤brown== rocks.",
        }),
      ],
    });

    const snippet = document.querySelector(".result-snippet");
    expect(snippet).toHaveTextContent("The fleet sails on past 🟤brown rocks.");
    expect(snippet?.textContent).not.toContain("🔴");
  });

  it("omits the heading line when it only repeats the note's title", () => {
    renderDialog({
      query: "homelab",
      results: [
        row({ heading_path: "Homelab" }),
        row({
          chunk_id: 2,
          note_slug: "atlas",
          note_title: "Homelab Atlas",
          heading_path: "Hosts",
        }),
      ],
    });

    const crumbs = Array.from(
      document.querySelectorAll(".result-breadcrumb"),
    ).map((el) => el.textContent);
    expect(crumbs).toEqual(["Hosts"]);
  });
});
