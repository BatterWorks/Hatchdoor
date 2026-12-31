import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";

import { CONTEXTUAL_HELP } from "../features/help";
import { HelpContext } from "../features/help/useHelp";
import { StartupGate } from "./StartupGate";
import type { StartupStatus } from "./useStartupStatus";

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
});

function renderGate(
  overrides: Partial<Parameters<typeof StartupGate>[0]> = {},
) {
  const props: Parameters<typeof StartupGate>[0] = {
    status: null,
    connectionIssue: false,
    hasSteppedPastGate: false,
    discoveryLoading: false,
    hasRegistryRecovery: false,
    hasNoVaults: false,
    onAcceptGemma: vi.fn(),
    onDeclineGemma: vi.fn(),
    children: <div>Private vault</div>,
    ...overrides,
  };
  render(<StartupGate {...props} />);
  return props;
}

describe("StartupGate", () => {
  it("holds the workspace unmounted until the first status answer lands (#339)", () => {
    // Mounting it now would only have it torn down a fetch later if that
    // answer is a model step, discarding its state and fetches.
    renderGate({ status: null });

    expect(screen.queryByText("Private vault")).not.toBeInTheDocument();
  });

  it("releases the hold when the first status poll fails, so a missing answer never locks anyone out", () => {
    renderGate({ status: null, connectionIssue: true });

    expect(screen.getByText("Private vault")).toBeVisible();
  });

  it("never holds a zero-Vault or broken-registry workspace, which never polls", () => {
    renderGate({ status: null, hasNoVaults: true });
    expect(screen.getByText("Private vault")).toBeVisible();

    cleanup();
    renderGate({ status: null, hasRegistryRecovery: true });
    expect(screen.getByText("Private vault")).toBeVisible();
  });

  it("offers the model choice again when terms are required after the gate has stepped aside (#339)", () => {
    // Nothing else in the app can accept or decline Gemma: a latched client
    // must not be left with search silently dead.
    renderGate({
      status: { state: "terms_required" },
      hasSteppedPastGate: true,
    });

    expect(screen.queryByText("Private vault")).not.toBeInTheDocument();
    expect(
      screen.getByRole("button", { name: "Accept terms and set up Gemma" }),
    ).toBeVisible();
  });

  it("does not re-gate a latched demo visitor on terms, since the demo server refuses the choice", () => {
    renderGate({
      status: { state: "terms_required" },
      hasSteppedPastGate: true,
      demoMode: true,
    });

    expect(screen.getByText("Private vault")).toBeVisible();
  });

  it("never shows a fresh demo visitor the operator model choice, since the demo server refuses it", () => {
    renderGate({
      status: { state: "terms_required" },
      hasSteppedPastGate: false,
      demoMode: true,
    });

    expect(screen.getByText("Private vault")).toBeVisible();
    expect(
      screen.queryByRole("button", { name: "Accept terms and set up Gemma" }),
    ).not.toBeInTheDocument();
    expect(
      screen.queryByRole("button", { name: "Use Nomic instead" }),
    ).not.toBeInTheDocument();
  });

  it("never asks someone who is no admin for the model choice", () => {
    renderGate({ status: { state: "terms_required" }, isAdmin: false });

    expect(screen.getByText("Private vault")).toBeVisible();
    expect(
      screen.queryByRole("button", { name: "Use Nomic instead" }),
    ).not.toBeInTheDocument();
  });

  it("mounts the vault immediately once the gate has stepped aside, even mid-scan", () => {
    renderGate({
      status: { state: "scanning" },
      hasSteppedPastGate: true,
    });

    expect(screen.getByText("Private vault")).toBeVisible();
  });

  it("mounts the vault immediately once indexing is ready", () => {
    renderGate({ status: { state: "ready" }, hasSteppedPastGate: true });

    expect(screen.getByText("Private vault")).toBeVisible();
  });

  it("mounts the vault immediately on a failed model download rather than blocking on it (#150)", () => {
    renderGate({
      status: { state: "failed", message: "model download failed" },
      hasSteppedPastGate: true,
    });

    expect(screen.getByText("Private vault")).toBeVisible();
  });

  it("explains Gemma terms before any model download and calls onAcceptGemma/onDeclineGemma", () => {
    const onAcceptGemma = vi.fn();
    const onDeclineGemma = vi.fn();
    renderGate({
      status: { state: "terms_required" },
      onAcceptGemma,
      onDeclineGemma,
    });

    expect(
      screen.getByRole("heading", { name: "Set up multilingual search" }),
    ).toBeVisible();
    expect(
      screen.getByText(/does not change ownership of your vault/i),
    ).toBeVisible();
    expect(
      screen.getByRole("link", { name: "Read Gemma Terms" }),
    ).toHaveAttribute("href", "https://ai.google.dev/gemma/terms");

    screen
      .getByRole("button", { name: "Accept terms and set up Gemma" })
      .click();
    expect(onAcceptGemma).toHaveBeenCalledTimes(1);

    screen.getByRole("button", { name: "Use Nomic instead" }).click();
    expect(onDeclineGemma).toHaveBeenCalledTimes(1);
  });

  it("shows model download progress while downloading, before the gate has stepped aside", () => {
    renderGate({
      status: {
        state: "downloading",
        model: "EmbeddingGemma 300M Q4",
        downloaded_bytes: 25,
        total_bytes: 100,
        percent: 25,
      },
    });

    expect(screen.queryByText("Private vault")).not.toBeInTheDocument();
    expect(
      screen.getByText(/Downloading EmbeddingGemma 300M Q4/),
    ).toBeVisible();
    expect(screen.getByRole("progressbar")).toHaveAttribute(
      "aria-valuenow",
      "25",
    );
  });

  it("stays stepped aside on a later downloading answer once it has stepped aside once (a retry never reopens the gate)", () => {
    // #150: the gate is seen at most once per session — a retry after a
    // failed model download must not re-block the workspace even though
    // `state` genuinely goes back to "downloading".
    renderGate({
      status: { state: "downloading", percent: 10 },
      hasSteppedPastGate: true,
    });

    expect(screen.getByText("Private vault")).toBeVisible();
  });

  it("never renders for scanning, indexing, zero Vaults, or any registry condition — those are not states this component ever sees gated", () => {
    const scanning: StartupStatus = { state: "scanning" };
    renderGate({ status: scanning, hasSteppedPastGate: true });
    expect(screen.getByText("Private vault")).toBeVisible();
  });

  it("waits for registry discovery and lets a recovery state override a model gate", () => {
    const modelSetup = { status: { state: "terms_required" as const } };
    renderGate({ ...modelSetup, discoveryLoading: true });
    // Undecided rather than gated or mounted: discovery may yet turn up a
    // recovery state that overrides the model step.
    expect(screen.queryByText("Private vault")).not.toBeInTheDocument();
    expect(
      screen.queryByRole("heading", { name: "Set up multilingual search" }),
    ).not.toBeInTheDocument();

    cleanup();
    renderGate({ ...modelSetup, hasRegistryRecovery: true });
    expect(screen.getByText("Private vault")).toBeVisible();
  });

  it("lets a resolved zero-Vault workspace override a model gate", () => {
    renderGate({
      status: { state: "terms_required" },
      hasNoVaults: true,
    });

    expect(screen.getByText("Private vault")).toBeVisible();
  });
});

describe("StartupGate's How does this work? link (#423)", () => {
  it("opens Help at choosing a search model", () => {
    const openHelp = vi.fn();
    render(
      <HelpContext.Provider
        value={{ openHelp, closeHelp: () => {}, isOpen: false }}
      >
        <StartupGate
          status={{ state: "terms_required" }}
          connectionIssue={false}
          hasSteppedPastGate={false}
          discoveryLoading={false}
          hasRegistryRecovery={false}
          hasNoVaults={false}
          onAcceptGemma={vi.fn()}
          onDeclineGemma={vi.fn()}
        >
          <div>Private vault</div>
        </StartupGate>
      </HelpContext.Provider>,
    );

    fireEvent.click(
      screen.getByRole("button", {
        name: "How does this work? Choosing a search model",
      }),
    );

    expect(openHelp).toHaveBeenCalledWith(
      CONTEXTUAL_HELP.modelChoice.page,
      CONTEXTUAL_HELP.modelChoice.heading,
    );
  });

  it("shows why Accept or Decline did not start setup, as an alert (#642)", () => {
    renderGate({
      status: { state: "terms_required" },
      actionError: "Model setup could not be started.",
    });

    expect(screen.getByRole("alert")).toHaveTextContent(
      "Model setup could not be started.",
    );
  });

  it("shows no alert while nothing has failed", () => {
    renderGate({ status: { state: "terms_required" } });

    expect(screen.queryByRole("alert")).not.toBeInTheDocument();
  });

  it("waits for an external search model without naming its server", () => {
    renderGate({
      status: {
        state: "downloading",
        step: "connect",
        model: "the external search model",
        message:
          "The external search model has not answered yet. Hatchdoor keeps trying; the log and get_model_setup_status say why.",
      },
    });

    expect(
      screen.getByText(
        "Connecting to the external search model set in .env. Your vault stays locked until it answers.",
      ),
    ).toBeInTheDocument();
    expect(
      screen.getByText(/has not answered yet\. Hatchdoor keeps trying/),
    ).toBeInTheDocument();
    expect(
      screen.getByRole("progressbar", {
        name: "Connecting to the search model",
      }),
    ).toBeInTheDocument();
    expect(screen.queryByText(/Gemma/)).not.toBeInTheDocument();
  });

  it("tells a finished download that is loading apart from a download (#642)", () => {
    renderGate({
      status: {
        state: "downloading",
        step: "load",
        model: "Nomic Embed Text v1.5",
      },
    });

    expect(
      screen.getByText(/Loading Nomic Embed Text v1\.5\./),
    ).toBeInTheDocument();
    expect(screen.getByText("Download complete")).toBeInTheDocument();
    expect(
      screen.getByRole("progressbar", { name: "Loading the search model" }),
    ).toBeInTheDocument();
  });
});
