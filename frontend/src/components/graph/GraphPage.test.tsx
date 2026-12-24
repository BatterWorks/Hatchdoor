import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
} from "@testing-library/react";
import type { Simulation } from "d3-force";
import { StrictMode } from "react";
import { MemoryRouter, Route, Routes } from "react-router-dom";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { setStoredScope } from "../../lib/storage";
import {
  collectionEnvelope,
  discoveryResponse,
  EIGHT_VAULTS,
  ONE_VAULT,
  participantFor,
  THREE_VAULTS,
  TWO_VAULTS,
} from "../../test/fixtures/vaults";
import type { GraphNode, VaultGraph, VaultSummary } from "../../types";
import { GraphPage } from "./GraphPage";
import * as graphSimulation from "./graphSimulation";
import type { SimLink, SimNode } from "./graphSimulation";

// Every simulation the page builds, so a test can count rebuilds and reach the
// live nodes. The real constructors run underneath.
vi.mock("./graphSimulation", async (importOriginal) => {
  const actual = await importOriginal<typeof import("./graphSimulation")>();
  return {
    ...actual,
    createGraphSimulation: vi.fn(actual.createGraphSimulation),
    createIslandSimulation: vi.fn(actual.createIslandSimulation),
  };
});

function jsonResponse(body: unknown): Response {
  return new Response(JSON.stringify(body), {
    status: 200,
    headers: { "content-type": "application/json" },
  });
}

function graphFor(vault: VaultSummary, nodeCount: number): VaultGraph {
  const nodes: GraphNode[] = Array.from({ length: nodeCount }, (_, i) => ({
    vault_id: vault.vault_id,
    slug: `note-${i}`,
    title: `Note ${i}`,
    primary_tag: null,
    backlink_count: 0,
  }));
  return {
    vault_id: vault.vault_id,
    vault_name: vault.name,
    nodes,
    edges: [],
  };
}

function mockDiscoveryAndGraph(vaults: VaultSummary[], graphEnvelope: unknown) {
  return vi
    .spyOn(globalThis, "fetch")
    .mockImplementation(async (input: RequestInfo | URL) => {
      const url = String(input);
      if (url.endsWith("/api/v1/vaults")) {
        return jsonResponse(discoveryResponse(vaults));
      }
      if (url.includes("/graph")) {
        return jsonResponse(graphEnvelope);
      }
      return jsonResponse({ error: "not found" });
    });
}

class ResizeObserverStub {
  observe() {}
  disconnect() {}
}

describe("GraphPage", () => {
  beforeEach(() => {
    vi.stubGlobal("ResizeObserver", ResizeObserverStub);
    vi.stubGlobal(
      "requestAnimationFrame",
      vi.fn(() => 1),
    );
    vi.stubGlobal("cancelAnimationFrame", vi.fn());
  });

  afterEach(() => {
    cleanup();
    vi.restoreAllMocks();
    vi.unstubAllGlobals();
    window.localStorage.clear();
  });

  it("requests the graph and renders the backend error", async () => {
    // A fresh Response per call — GraphPage now also fetches vault discovery
    // (#143), and a single shared Response object's body can only be read
    // once across both calls.
    const fetchMock = vi.spyOn(globalThis, "fetch").mockImplementation(
      async () =>
        new Response(
          JSON.stringify({
            code: "vault_read_unavailable",
            message: "Graph index is unavailable",
            retryable: true,
          }),
          {
            status: 503,
            headers: { "content-type": "application/json" },
          },
        ),
    );

    render(
      <MemoryRouter>
        <GraphPage />
      </MemoryRouter>,
    );

    expect(screen.getByText("Mapping your vault…")).toBeVisible();
    expect(
      await screen.findByRole("heading", { name: "Graph Unavailable" }),
    ).toBeVisible();
    expect(screen.getByText("Graph index is unavailable")).toBeVisible();
    // useVaultScope() defaults to "all" (nothing stored) — the collection
    // route is scoped by that value.
    expect(fetchMock).toHaveBeenCalledWith(
      "/api/v1/vaults/all/graph",
      expect.objectContaining({ signal: expect.any(AbortSignal) }),
    );
  });
});

describe("GraphPage with the server away (#845)", () => {
  beforeEach(() => {
    vi.stubGlobal("ResizeObserver", ResizeObserverStub);
    vi.stubGlobal(
      "requestAnimationFrame",
      vi.fn(() => 1),
    );
    vi.stubGlobal("cancelAnimationFrame", vi.fn());
  });

  afterEach(() => {
    cleanup();
    vi.restoreAllMocks();
    vi.unstubAllGlobals();
    window.localStorage.clear();
  });

  // Under StrictMode the re-read for the collection's revision supersedes the
  // first read, whose failure is then nobody's: the page used to be left with
  // "Could not load graph data." and no reason.
  it.each([false, true])(
    "says so, and draws the graph on Try again (StrictMode: %s)",
    async (strict) => {
      let away = true;
      vi.spyOn(globalThis, "fetch").mockImplementation(
        async (input: RequestInfo | URL) => {
          const url = String(input);
          if (url.includes("/graph")) {
            if (away) throw new TypeError("Failed to fetch");
            return jsonResponse(
              collectionEnvelope(
                "all",
                [graphFor(ONE_VAULT[0], 4)],
                [participantFor(ONE_VAULT[0], "fresh")],
              ),
            );
          }
          if (url.endsWith("/api/v1/vaults")) {
            return jsonResponse(discoveryResponse([...ONE_VAULT]));
          }
          return jsonResponse({ data: [] });
        },
      );
      const page = (
        <MemoryRouter>
          <GraphPage />
        </MemoryRouter>
      );
      render(strict ? <StrictMode>{page}</StrictMode> : page);

      expect(
        await screen.findByText(
          "Could not reach the Hatchdoor server. It may be restarting. Your notes are untouched.",
        ),
      ).toBeVisible();
      // "0 nodes" would claim an empty Vault nobody has counted.
      expect(screen.queryByText("nodes")).not.toBeInTheDocument();

      away = false;
      fireEvent.click(screen.getByRole("button", { name: "Try again" }));
      await waitFor(() =>
        expect(screen.queryByText("Graph Unavailable")).not.toBeInTheDocument(),
      );
      expect(await screen.findByText("Vault · Knowledge Graph")).toBeVisible();
    },
  );
});

describe("GraphPage — all-Vault islands (#143)", () => {
  beforeEach(() => {
    vi.stubGlobal("ResizeObserver", ResizeObserverStub);
    vi.stubGlobal(
      "requestAnimationFrame",
      vi.fn(() => 1),
    );
    vi.stubGlobal("cancelAnimationFrame", vi.fn());
  });

  afterEach(() => {
    cleanup();
    vi.restoreAllMocks();
    vi.unstubAllGlobals();
    window.localStorage.clear();
  });

  it("stays the single-Vault shape at one enabled Vault, even under all scope", async () => {
    mockDiscoveryAndGraph(
      ONE_VAULT,
      collectionEnvelope(
        "all",
        [graphFor(ONE_VAULT[0], 4)],
        [participantFor(ONE_VAULT[0], "fresh")],
      ),
    );

    render(
      <MemoryRouter>
        <GraphPage />
      </MemoryRouter>,
    );

    expect(await screen.findByText("Vault · Knowledge Graph")).toBeVisible();
    expect(
      screen.queryByText("ALL VAULTS · KNOWLEDGE GRAPH"),
    ).not.toBeInTheDocument();
  });

  it.each([
    ["two", TWO_VAULTS],
    ["three", THREE_VAULTS],
    ["eight", EIGHT_VAULTS],
  ] as const)(
    "draws the ALL VAULTS field with totals summed across islands, at %s Vaults",
    async (_label, vaults) => {
      const graphs = vaults.map((vault, i) => graphFor(vault, i + 1));
      mockDiscoveryAndGraph(
        vaults,
        collectionEnvelope(
          "all",
          graphs,
          vaults.map((vault) => participantFor(vault, "fresh")),
        ),
      );

      render(
        <MemoryRouter>
          <GraphPage />
        </MemoryRouter>,
      );

      expect(
        await screen.findByText("ALL VAULTS · KNOWLEDGE GRAPH"),
      ).toBeVisible();

      const expectedNodes = graphs.reduce((sum, g) => sum + g.nodes.length, 0);
      await waitFor(() => {
        const metaNums = document.querySelectorAll(".graph-meta-num");
        expect(metaNums[0]).toHaveTextContent(String(expectedNodes));
        expect(metaNums[1]).toHaveTextContent("0");
      });
      expect(screen.queryByText(/could not be drawn/)).not.toBeInTheDocument();
    },
  );

  it("names only the Vault that could not be drawn, in a warn-ink line, at three Vaults", async () => {
    const [alpha, beta, gamma] = THREE_VAULTS;
    mockDiscoveryAndGraph(
      THREE_VAULTS,
      collectionEnvelope(
        "all",
        [graphFor(alpha, 2), graphFor(beta, 3)],
        [
          participantFor(alpha, "fresh"),
          participantFor(beta, "fresh"),
          participantFor(gamma, "unavailable"),
        ],
      ),
    );

    render(
      <MemoryRouter>
        <GraphPage />
      </MemoryRouter>,
    );

    expect(
      await screen.findByText(`${gamma.name} could not be drawn.`),
    ).toHaveClass("graph-not-drawn");
  });

  it("names every Vault that could not be drawn, at eight Vaults", async () => {
    const drawn = EIGHT_VAULTS.slice(0, 6);
    const missing = EIGHT_VAULTS.slice(6);
    mockDiscoveryAndGraph(
      EIGHT_VAULTS,
      collectionEnvelope(
        "all",
        drawn.map((vault, i) => graphFor(vault, i + 1)),
        [
          ...drawn.map((vault) => participantFor(vault, "fresh")),
          ...missing.map((vault) => participantFor(vault, "unavailable")),
        ],
      ),
    );

    render(
      <MemoryRouter>
        <GraphPage />
      </MemoryRouter>,
    );

    expect(
      await screen.findByText(
        `${missing[0].name} and ${missing[1].name} could not be drawn.`,
      ),
    ).toBeVisible();
  });

  it("stays in island mode when only one of several enabled Vaults answered, naming the rest", async () => {
    const [alpha, beta, gamma] = THREE_VAULTS;
    mockDiscoveryAndGraph(
      THREE_VAULTS,
      collectionEnvelope(
        "all",
        [graphFor(alpha, 2)],
        [
          participantFor(alpha, "fresh"),
          participantFor(beta, "unavailable"),
          participantFor(gamma, "unavailable"),
        ],
      ),
    );

    render(
      <MemoryRouter>
        <GraphPage />
      </MemoryRouter>,
    );

    // A Vault going down doesn't collapse the shape back to the plain
    // single-graph page — it's still an island field, just with fewer
    // islands and both gaps named.
    expect(
      await screen.findByText("ALL VAULTS · KNOWLEDGE GRAPH"),
    ).toBeVisible();
    expect(
      await screen.findByText(
        `${beta.name} and ${gamma.name} could not be drawn.`,
      ),
    ).toBeVisible();
  });

  it("renders today's narrowed graph page unchanged when scope is one Vault", async () => {
    const [alpha] = THREE_VAULTS;
    setStoredScope(alpha.vault_id);
    mockDiscoveryAndGraph(
      THREE_VAULTS,
      collectionEnvelope(
        alpha.vault_id,
        [graphFor(alpha, 5)],
        [participantFor(alpha, "fresh")],
      ),
    );

    render(
      <MemoryRouter>
        <GraphPage />
      </MemoryRouter>,
    );

    expect(await screen.findByText("Vault · Knowledge Graph")).toBeVisible();
    expect(
      screen.queryByText("ALL VAULTS · KNOWLEDGE GRAPH"),
    ).not.toBeInTheDocument();
    expect(screen.queryByText(/could not be drawn/)).not.toBeInTheDocument();
  });
});

describe("GraphPage — settles instantly under prefers-reduced-motion (#147)", () => {
  beforeEach(() => {
    vi.stubGlobal("ResizeObserver", ResizeObserverStub);
    vi.stubGlobal(
      "requestAnimationFrame",
      vi.fn(() => 1),
    );
    vi.stubGlobal("cancelAnimationFrame", vi.fn());
    vi.stubGlobal("matchMedia", (query: string) => ({
      matches: query === "(prefers-reduced-motion: reduce)",
      media: query,
      onchange: null,
      addEventListener: () => {},
      removeEventListener: () => {},
      dispatchEvent: () => false,
    }));
  });

  afterEach(() => {
    cleanup();
    vi.restoreAllMocks();
    vi.unstubAllGlobals();
    window.localStorage.clear();
  });

  it("still draws the plain single-graph page with reduced motion preferred", async () => {
    const [alpha] = THREE_VAULTS;
    setStoredScope(alpha.vault_id);
    mockDiscoveryAndGraph(
      THREE_VAULTS,
      collectionEnvelope(
        alpha.vault_id,
        [graphFor(alpha, 5)],
        [participantFor(alpha, "fresh")],
      ),
    );

    render(
      <MemoryRouter>
        <GraphPage />
      </MemoryRouter>,
    );

    expect(await screen.findByText("Vault · Knowledge Graph")).toBeVisible();
  });

  it("still draws the all-Vault island field with reduced motion preferred", async () => {
    const graphs = THREE_VAULTS.map((vault, i) => graphFor(vault, i + 1));
    mockDiscoveryAndGraph(
      THREE_VAULTS,
      collectionEnvelope(
        "all",
        graphs,
        THREE_VAULTS.map((vault) => participantFor(vault, "fresh")),
      ),
    );

    render(
      <MemoryRouter>
        <GraphPage />
      </MemoryRouter>,
    );

    expect(
      await screen.findByText("ALL VAULTS · KNOWLEDGE GRAPH"),
    ).toBeVisible();
  });
});

// ── stability (#336) ─────────────────────────────────────────────────────────

type Sim = Simulation<SimNode, SimLink>;

function builtSimulations(): Sim[] {
  return [
    ...vi.mocked(graphSimulation.createGraphSimulation).mock.results,
    ...vi.mocked(graphSimulation.createIslandSimulation).mock.results,
  ].map((result) => result.value as Sim);
}

function emitRevision(revision: number) {
  for (const source of window.__hatchdoorEventSources) {
    if (source.url.includes("/api/v1/vaults/events")) {
      source.emit(
        "vault-collection-revision",
        JSON.stringify({ collection_revision: revision }),
      );
    }
  }
}

/** A graph route whose answer the test can change between reads, behind a
 * discovery route that can change too. */
function mockLiveCollection(initial: {
  vaults: VaultSummary[];
  graphs: VaultGraph[];
}) {
  const live = { ...initial };
  const graphReads = { count: 0 };
  vi.spyOn(globalThis, "fetch").mockImplementation(
    async (input: RequestInfo | URL) => {
      const url = String(input);
      if (url.endsWith("/api/v1/vaults")) {
        return jsonResponse(discoveryResponse(live.vaults));
      }
      if (url.includes("/graph")) {
        graphReads.count += 1;
        return jsonResponse(
          collectionEnvelope(
            "all",
            live.graphs,
            live.vaults.map((vault) => participantFor(vault, "fresh")),
          ),
        );
      }
      return jsonResponse({ error: "not found" });
    },
  );
  return { live, graphReads };
}

function touchEvent(
  type: string,
  touches: { clientX: number; clientY: number }[],
  changed = touches,
): Event {
  const event = new Event(type, { bubbles: true, cancelable: true });
  Object.defineProperty(event, "touches", { value: touches });
  Object.defineProperty(event, "changedTouches", { value: changed });
  return event;
}

function canvas(): HTMLCanvasElement {
  const element = document.querySelector("canvas");
  if (!element) throw new Error("no canvas");
  return element;
}

describe("GraphPage — stability (#336)", () => {
  let resizeCallbacks: (() => void)[];

  beforeEach(() => {
    resizeCallbacks = [];
    vi.stubGlobal(
      "ResizeObserver",
      class {
        constructor(callback: () => void) {
          resizeCallbacks.push(callback);
        }
        observe() {}
        disconnect() {}
      },
    );
    vi.stubGlobal(
      "requestAnimationFrame",
      vi.fn(() => 1),
    );
    vi.stubGlobal("cancelAnimationFrame", vi.fn());
    vi.mocked(graphSimulation.createGraphSimulation).mockClear();
    vi.mocked(graphSimulation.createIslandSimulation).mockClear();
  });

  afterEach(() => {
    for (const sim of builtSimulations()) sim.stop();
    cleanup();
    vi.restoreAllMocks();
    vi.unstubAllGlobals();
    window.localStorage.clear();
  });

  it("folds a note write into the live layout instead of rebuilding it", async () => {
    const [solo] = ONE_VAULT;
    const { live, graphReads } = mockLiveCollection({
      vaults: ONE_VAULT,
      graphs: [graphFor(solo, 3)],
    });

    render(
      <MemoryRouter>
        <GraphPage />
      </MemoryRouter>,
    );
    await waitFor(() =>
      expect(document.querySelector(".graph-meta-num")).toHaveTextContent("3"),
    );
    await waitFor(() => expect(builtSimulations()).toHaveLength(1));
    const [sim] = builtSimulations();
    const before = [...sim.nodes()];
    before[0].x = 321;
    const readsBefore = graphReads.count;

    // A note is written: the index turn moves the collection revision, and
    // the graph now has a fourth note.
    live.graphs = [graphFor(solo, 4)];
    act(() => emitRevision(99));

    await waitFor(() =>
      expect(document.querySelector(".graph-meta-num")).toHaveTextContent("4"),
    );
    expect(graphReads.count).toBeGreaterThan(readsBefore);
    // Same simulation, same node objects, same positions.
    expect(builtSimulations()).toHaveLength(1);
    await waitFor(() => expect(sim.nodes()).toHaveLength(4));
    expect(sim.nodes().slice(0, 3)).toEqual(before);
    expect(sim.nodes()[0]).toBe(before[0]);
  });

  it("repaints island captions on a Vault status change without rebuilding the field", async () => {
    const [alpha, beta] = TWO_VAULTS;
    const { live } = mockLiveCollection({
      vaults: TWO_VAULTS,
      graphs: [graphFor(alpha, 2), graphFor(beta, 3)],
    });

    render(
      <MemoryRouter>
        <GraphPage />
      </MemoryRouter>,
    );
    expect(
      await screen.findByText("ALL VAULTS · KNOWLEDGE GRAPH"),
    ).toBeVisible();
    await waitFor(() => expect(builtSimulations()).toHaveLength(1));

    // Beta's index turn: `search` goes `indexing` and back, twice publishing
    // a new Vault list with identical graph data.
    live.vaults = [alpha, { ...beta, search: "indexing" }];
    act(() => emitRevision(50));
    await waitFor(() =>
      expect(
        vi
          .mocked(globalThis.fetch)
          .mock.calls.filter(([url]) => String(url).includes("/graph")).length,
      ).toBeGreaterThanOrEqual(2),
    );
    live.vaults = [alpha, beta];
    act(() => emitRevision(51));
    await waitFor(() =>
      expect(
        vi
          .mocked(globalThis.fetch)
          .mock.calls.filter(([url]) => String(url).includes("/graph")).length,
      ).toBeGreaterThanOrEqual(3),
    );
    await new Promise((resolve) => setTimeout(resolve, 20));

    expect(builtSimulations()).toHaveLength(1);
  });

  describe("drag lifecycle", () => {
    // One node, pinned by the stubbed scatter at world (0,0), which the page
    // maps to canvas (0,0) here (jsdom lays nothing out).
    async function renderOneNode(): Promise<{ sim: Sim; node: SimNode }> {
      vi.spyOn(Math, "random").mockReturnValue(0.5);
      mockLiveCollection({
        vaults: ONE_VAULT,
        graphs: [graphFor(ONE_VAULT[0], 1)],
      });
      render(
        <MemoryRouter>
          <GraphPage />
        </MemoryRouter>,
      );
      await waitFor(() => expect(builtSimulations()).toHaveLength(1));
      const [sim] = builtSimulations();
      return { sim, node: sim.nodes()[0] };
    }

    function expectReleased(sim: Sim, node: SimNode) {
      expect(node.fx).toBeNull();
      expect(node.fy).toBeNull();
      expect(sim.alphaTarget()).toBe(0);
    }

    it("releases a mouse-dragged node when the pointer leaves with no button held", async () => {
      const { sim, node } = await renderOneNode();
      fireEvent.mouseDown(canvas(), { clientX: 0, clientY: 0, button: 0 });
      fireEvent.mouseMove(window, { clientX: 20, clientY: 20, buttons: 1 });
      expect(node.fx).toBeCloseTo(20 / 0.9);
      expect(sim.alphaTarget()).toBeGreaterThan(0);

      fireEvent.mouseLeave(canvas(), { buttons: 0 });

      expectReleased(sim, node);
    });

    it("keeps following a drag that leaves the canvas with the button held, then releases on mouseup", async () => {
      const { sim, node } = await renderOneNode();
      fireEvent.mouseDown(canvas(), { clientX: 0, clientY: 0, button: 0 });
      fireEvent.mouseLeave(canvas(), { buttons: 1 });
      fireEvent.mouseMove(window, { clientX: 45, clientY: 0, buttons: 1 });
      expect(node.fx).toBeCloseTo(50);

      fireEvent.mouseUp(window, { clientX: 45, clientY: 0 });

      expectReleased(sim, node);
    });

    it("releases a touch-dragged node when a second finger starts a pinch", async () => {
      const { sim, node } = await renderOneNode();
      canvas().dispatchEvent(
        touchEvent("touchstart", [{ clientX: 0, clientY: 0 }]),
      );
      canvas().dispatchEvent(
        touchEvent("touchmove", [{ clientX: 20, clientY: 20 }]),
      );
      expect(sim.alphaTarget()).toBeGreaterThan(0);

      canvas().dispatchEvent(
        touchEvent("touchstart", [
          { clientX: 20, clientY: 20 },
          { clientX: 120, clientY: 120 },
        ]),
      );

      expectReleased(sim, node);
    });

    it("releases a touch-dragged node when the system cancels the touch", async () => {
      const { sim, node } = await renderOneNode();
      canvas().dispatchEvent(
        touchEvent("touchstart", [{ clientX: 0, clientY: 0 }]),
      );
      canvas().dispatchEvent(
        touchEvent("touchmove", [{ clientX: 20, clientY: 20 }]),
      );
      expect(sim.alphaTarget()).toBeGreaterThan(0);

      canvas().dispatchEvent(
        touchEvent("touchcancel", [], [{ clientX: 20, clientY: 20 }]),
      );

      expectReleased(sim, node);
    });
  });

  describe("resize and density", () => {
    let size: { w: number; h: number };

    beforeEach(() => {
      size = { w: 400, h: 300 };
      vi.spyOn(
        HTMLElement.prototype,
        "getBoundingClientRect",
      ).mockImplementation(function (this: HTMLElement) {
        const laidOut = this.classList.contains("graph-canvas-wrap");
        return {
          x: 0,
          y: 0,
          left: 0,
          top: 0,
          width: laidOut ? size.w : 0,
          height: laidOut ? size.h : 0,
          right: laidOut ? size.w : 0,
          bottom: laidOut ? size.h : 0,
          toJSON: () => ({}),
        };
      });
      vi.spyOn(HTMLElement.prototype, "clientWidth", "get").mockImplementation(
        () => size.w,
      );
      vi.spyOn(HTMLElement.prototype, "clientHeight", "get").mockImplementation(
        () => size.h,
      );
    });

    it("keeps the centre of the view in view when the canvas is rotated", async () => {
      vi.spyOn(Math, "random").mockReturnValue(0.5);
      mockLiveCollection({
        vaults: ONE_VAULT,
        graphs: [graphFor(ONE_VAULT[0], 1)],
      });
      render(
        <MemoryRouter>
          <GraphPage />
        </MemoryRouter>,
      );
      await waitFor(() => expect(builtSimulations()).toHaveLength(1));
      const [sim] = builtSimulations();
      const node = sim.nodes()[0];

      // Landscape to portrait: the node at world (0,0) sat at the old centre.
      size = { w: 300, h: 400 };
      act(() => resizeCallbacks.forEach((callback) => callback()));

      // It is now at the new centre, where a press lands on it.
      fireEvent.mouseDown(canvas(), { clientX: 150, clientY: 200, button: 0 });
      fireEvent.mouseMove(window, { clientX: 150, clientY: 200, buttons: 1 });
      expect(node.fx).toBeCloseTo(0);
      expect(node.fy).toBeCloseTo(0);
      fireEvent.mouseUp(window, { clientX: 150, clientY: 200 });
    });

    it("re-sizes the canvas buffer when the display density changes", async () => {
      const dprListeners: (() => void)[] = [];
      vi.stubGlobal("matchMedia", (query: string) => ({
        matches: false,
        media: query,
        onchange: null,
        addEventListener: (_type: string, listener: () => void) => {
          if (query.startsWith("(resolution")) dprListeners.push(listener);
        },
        removeEventListener: () => {},
        dispatchEvent: () => false,
      }));
      vi.stubGlobal("devicePixelRatio", 1);
      mockLiveCollection({
        vaults: ONE_VAULT,
        graphs: [graphFor(ONE_VAULT[0], 1)],
      });
      render(
        <MemoryRouter>
          <GraphPage />
        </MemoryRouter>,
      );
      await waitFor(() => expect(canvas().width).toBe(400));

      // Moved to a 2x display: no CSS size change, so no resize observation.
      vi.stubGlobal("devicePixelRatio", 2);
      act(() => dprListeners.forEach((listener) => listener()));

      expect(canvas().width).toBe(800);
      expect(canvas().height).toBe(600);
    });
  });

  describe("an empty graph", () => {
    it("says the Vault has no notes yet", async () => {
      mockLiveCollection({
        vaults: ONE_VAULT,
        graphs: [graphFor(ONE_VAULT[0], 0)],
      });
      render(
        <MemoryRouter>
          <GraphPage />
        </MemoryRouter>,
      );
      expect(
        await screen.findByRole("heading", { name: "No Notes Yet" }),
      ).toBeVisible();
      expect(screen.getByText(/This Vault has no notes yet/)).toBeVisible();
    });

    it("says which Vault is still being indexed rather than that it is empty", async () => {
      const indexing = { ...ONE_VAULT[0], search: "indexing" as const };
      mockLiveCollection({
        vaults: [indexing],
        graphs: [graphFor(indexing, 0)],
      });
      render(
        <MemoryRouter>
          <GraphPage />
        </MemoryRouter>,
      );
      expect(
        await screen.findByText(`${indexing.name} is still being indexed.`),
      ).toBeVisible();
    });

    it("draws no empty-state block over a graph with notes", async () => {
      mockLiveCollection({
        vaults: ONE_VAULT,
        graphs: [graphFor(ONE_VAULT[0], 2)],
      });
      render(
        <MemoryRouter>
          <GraphPage />
        </MemoryRouter>,
      );
      await waitFor(() =>
        expect(document.querySelector(".graph-meta-num")).toHaveTextContent(
          "2",
        ),
      );
      expect(
        screen.queryByRole("heading", { name: "No Notes Yet" }),
      ).toBeNull();
    });
  });
});

describe("GraphPage — opening a note on touch (#337)", () => {
  beforeEach(() => {
    vi.stubGlobal("ResizeObserver", ResizeObserverStub);
    vi.stubGlobal(
      "requestAnimationFrame",
      vi.fn(() => 1),
    );
    vi.stubGlobal("cancelAnimationFrame", vi.fn());
    vi.mocked(graphSimulation.createGraphSimulation).mockClear();
    vi.mocked(graphSimulation.createIslandSimulation).mockClear();
  });

  afterEach(() => {
    for (const sim of builtSimulations()) sim.stop();
    cleanup();
    vi.restoreAllMocks();
    vi.unstubAllGlobals();
    window.localStorage.clear();
  });

  // One leaf note at world (0,0), which the page maps to canvas (0,0) here
  // (jsdom lays nothing out), drawn about 3.6px across at the 0.9 landing
  // zoom.
  async function renderOneNode() {
    vi.spyOn(Math, "random").mockReturnValue(0.5);
    mockLiveCollection({
      vaults: ONE_VAULT,
      graphs: [graphFor(ONE_VAULT[0], 1)],
    });
    render(
      <MemoryRouter initialEntries={["/graph"]}>
        <Routes>
          <Route path="/graph" element={<GraphPage />} />
          <Route path="/v/:vaultId/n/:slug" element={<p>Opened the note</p>} />
        </Routes>
      </MemoryRouter>,
    );
    await waitFor(() => expect(builtSimulations()).toHaveLength(1));
  }

  function tap(clientX: number, clientY: number) {
    act(() => {
      canvas().dispatchEvent(touchEvent("touchstart", [{ clientX, clientY }]));
      canvas().dispatchEvent(
        touchEvent("touchend", [], [{ clientX, clientY }]),
      );
    });
  }

  it("selects a leaf note with a tap 12px off its centre", async () => {
    await renderOneNode();

    tap(12, 0);

    expect(screen.getByText("Note 0")).toBeVisible();
    expect(screen.getByRole("button", { name: "Open note" })).toBeVisible();
  });

  it("opens the selected note with a second tap, however long after the first", async () => {
    await renderOneNode();
    tap(0, 0);
    // Past the old 500ms double-tap window.
    await new Promise((resolve) => setTimeout(resolve, 600));

    tap(0, 0);

    expect(await screen.findByText("Opened the note")).toBeVisible();
  });

  it("opens the selected note from the Open note button", async () => {
    await renderOneNode();
    tap(0, 0);

    fireEvent.click(screen.getByRole("button", { name: "Open note" }));

    expect(await screen.findByText("Opened the note")).toBeVisible();
  });

  it("clears the selection with a tap on open canvas", async () => {
    await renderOneNode();
    tap(0, 0);
    expect(screen.getByRole("button", { name: "Open note" })).toBeVisible();

    tap(200, 200);

    expect(
      screen.queryByRole("button", { name: "Open note" }),
    ).not.toBeInTheDocument();
  });
});

describe("GraphPage — reaching notes from the keyboard (#648)", () => {
  beforeEach(() => {
    vi.stubGlobal("ResizeObserver", ResizeObserverStub);
    vi.stubGlobal(
      "requestAnimationFrame",
      vi.fn(() => 1),
    );
    vi.stubGlobal("cancelAnimationFrame", vi.fn());
    vi.mocked(graphSimulation.createGraphSimulation).mockClear();
    vi.mocked(graphSimulation.createIslandSimulation).mockClear();
  });

  afterEach(() => {
    for (const sim of builtSimulations()) sim.stop();
    cleanup();
    vi.restoreAllMocks();
    vi.unstubAllGlobals();
    window.localStorage.clear();
  });

  // Stored out of title order, with a number that sorts wrongly as text, so
  // the order the keys walk is the page's own sort and nothing else.
  function unsortedGraph(): VaultGraph {
    const graph = graphFor(ONE_VAULT[0], 3);
    graph.nodes[0].title = "Note 10";
    graph.nodes[1].title = "Note 2";
    graph.nodes[2].title = "Apple";
    return graph;
  }

  async function renderThreeNotes() {
    vi.spyOn(Math, "random").mockReturnValue(0.5);
    mockLiveCollection({
      vaults: ONE_VAULT,
      graphs: [unsortedGraph()],
    });
    render(
      <MemoryRouter initialEntries={["/graph"]}>
        <Routes>
          <Route path="/graph" element={<GraphPage />} />
          <Route path="/v/:vaultId/n/:slug" element={<p>Opened the note</p>} />
        </Routes>
      </MemoryRouter>,
    );
    await waitFor(() => expect(builtSimulations()).toHaveLength(1));
    return screen.getByRole("application", { name: "Note graph" });
  }

  function press(target: HTMLElement, key: string) {
    act(() => {
      fireEvent.keyDown(target, { key });
    });
  }

  it("names the canvas and puts it in the Tab order", async () => {
    const graph = await renderThreeNotes();

    expect(graph).toBe(canvas());
    expect(graph.tabIndex).toBe(0);
  });

  it("steps through notes in title order with the arrow keys", async () => {
    const graph = await renderThreeNotes();

    press(graph, "ArrowRight");
    expect(screen.getByRole("status")).toHaveTextContent("Apple");
    press(graph, "ArrowDown");
    expect(screen.getByRole("status")).toHaveTextContent("Note 2");
    press(graph, "ArrowRight");
    expect(screen.getByRole("status")).toHaveTextContent("Note 10");
    press(graph, "ArrowLeft");
    expect(screen.getByRole("status")).toHaveTextContent("Note 2");
    press(graph, "Home");
    press(graph, "ArrowUp");
    expect(screen.getByRole("status")).toHaveTextContent("Note 10");
    press(graph, "Home");
    expect(screen.getByRole("status")).toHaveTextContent("Apple");
    press(graph, "End");
    expect(screen.getByRole("status")).toHaveTextContent("Note 10");
    expect(screen.getByRole("button", { name: "Open note" })).toBeVisible();
  });

  it("leaves a key held with Alt, Ctrl or Cmd to the browser", async () => {
    const graph = await renderThreeNotes();

    for (const modifier of ["altKey", "ctrlKey", "metaKey"] as const) {
      const event = new KeyboardEvent("keydown", {
        key: "ArrowLeft",
        bubbles: true,
        cancelable: true,
        [modifier]: true,
      });
      act(() => {
        graph.dispatchEvent(event);
      });
      expect(event.defaultPrevented).toBe(false);
    }
    expect(
      screen.queryByRole("button", { name: "Open note" }),
    ).not.toBeInTheDocument();
  });

  it("opens the selected note with Enter", async () => {
    const graph = await renderThreeNotes();
    press(graph, "ArrowRight");

    press(graph, "Enter");

    expect(await screen.findByText("Opened the note")).toBeVisible();
  });

  it("clears the selection with Escape", async () => {
    const graph = await renderThreeNotes();
    press(graph, "ArrowRight");

    press(graph, "Escape");

    expect(
      screen.queryByRole("button", { name: "Open note" }),
    ).not.toBeInTheDocument();
    expect(screen.getByRole("status")).toHaveTextContent("");
  });
});

describe("GraphPage: the first view on a narrow screen (#853)", () => {
  let screenSize: { w: number; h: number };
  let narrow: boolean;
  let resizeCallbacks: (() => void)[];
  let frames: FrameRequestCallback[];
  // What the last frame drew: the view it drew under, and its texts with their
  // horizontal extent at the stubbed 6px a character.
  let view: { x: number; y: number; k: number };
  let texts: { text: string; left: number; right: number; y: number }[];

  beforeEach(() => {
    screenSize = { w: 390, h: 640 };
    narrow = true;
    resizeCallbacks = [];
    frames = [];
    view = { x: 0, y: 0, k: 1 };
    texts = [];
    vi.stubGlobal(
      "ResizeObserver",
      class {
        constructor(callback: () => void) {
          resizeCallbacks.push(callback);
        }
        observe() {}
        disconnect() {}
      },
    );
    vi.stubGlobal("requestAnimationFrame", (callback: FrameRequestCallback) =>
      frames.push(callback),
    );
    vi.stubGlobal("cancelAnimationFrame", () => {
      frames = [];
    });
    vi.stubGlobal("matchMedia", (query: string) => ({
      matches:
        query === "(prefers-reduced-motion: reduce)" ||
        (narrow && query === "(max-width: 920px)"),
      media: query,
      onchange: null,
      addEventListener: () => {},
      removeEventListener: () => {},
      dispatchEvent: () => false,
    }));
    vi.spyOn(HTMLElement.prototype, "clientWidth", "get").mockImplementation(
      () => screenSize.w,
    );
    vi.spyOn(HTMLElement.prototype, "clientHeight", "get").mockImplementation(
      () => screenSize.h,
    );
    vi.spyOn(HTMLElement.prototype, "getBoundingClientRect").mockImplementation(
      () => new DOMRect(0, 0, screenSize.w, screenSize.h),
    );
    const context = {
      measureText: (text: string) => ({ width: text.length * 6 }),
      translate: (x: number, y: number) => {
        view = { ...view, x, y };
        texts = [];
      },
      scale: (k: number) => {
        view = { ...view, k };
      },
      fillText: (text: string, x: number, y: number) => {
        const half = text.length * 3;
        texts.push({ text, left: x - half, right: x + half, y });
      },
    };
    vi.spyOn(HTMLCanvasElement.prototype, "getContext").mockReturnValue(
      new Proxy(context, {
        get: (target, key) =>
          key in target ? target[key as keyof typeof target] : () => {},
        set: () => true,
      }) as unknown as CanvasRenderingContext2D,
    );
    vi.mocked(graphSimulation.createGraphSimulation).mockClear();
    vi.mocked(graphSimulation.createIslandSimulation).mockClear();
  });

  afterEach(() => {
    for (const sim of builtSimulations()) sim.stop();
    cleanup();
    vi.restoreAllMocks();
    vi.unstubAllGlobals();
    window.localStorage.clear();
  });

  // A finger held down keeps the page asking for frames, so a few are enough.
  function drawFrames() {
    act(() => {
      for (let i = 0; i < 5 && frames.length > 0; i++) frames.shift()?.(0);
    });
  }

  async function renderVaults(vaults: VaultSummary[], notes: number) {
    const collection = mockLiveCollection({
      vaults,
      graphs: vaults.map((vault) => graphFor(vault, notes)),
    });
    render(
      <MemoryRouter>
        <GraphPage />
      </MemoryRouter>,
    );
    await waitFor(() => expect(builtSimulations()).toHaveLength(1));
    drawFrames();
    return { ...collection, sim: builtSimulations()[0] };
  }

  const columns = (sim: Sim) =>
    new Set(sim.nodes().map((node) => node.islandCx)).size;

  function resizeTo(w: number, h: number, isNarrow = narrow) {
    screenSize = { w, h };
    narrow = isNarrow;
    act(() => resizeCallbacks.forEach((callback) => callback()));
    drawFrames();
  }

  function touch(type: string, x: number, y: number) {
    const point = [{ clientX: x, clientY: y }];
    act(() => {
      canvas().dispatchEvent(
        touchEvent(type, type === "touchend" ? [] : point, point),
      );
    });
    drawFrames();
  }

  it("lays eight Vaults out in two columns with every name inside the screen", async () => {
    const { sim } = await renderVaults(EIGHT_VAULTS, 5);

    expect(columns(sim)).toBe(2);
    for (const vault of EIGHT_VAULTS) {
      const name = texts.find(({ text }) => text === vault.name);
      expect(name?.left).toBeGreaterThanOrEqual(0);
      expect(name?.right).toBeLessThanOrEqual(390);
    }
  });

  it("starts a field too tall for the screen at its first Vault", async () => {
    await renderVaults(EIGHT_VAULTS, 60);

    expect(view.k).toBeCloseTo(graphSimulation.ISLAND_FIT_MIN_SCALE);
    const first = texts.find(({ text }) => text === EIGHT_VAULTS[0].name);
    expect(first?.y).toBeGreaterThan(0);
    expect(first?.y).toBeLessThan(60);
  });

  it("keeps the square grid on a wide screen, and on a phone on its side", async () => {
    narrow = false;
    const { sim } = await renderVaults(EIGHT_VAULTS, 5);
    expect(columns(sim)).toBe(3);

    resizeTo(800, 300, true);
    expect(columns(sim)).toBe(3);
  });

  it("opens one Vault with every note on screen, where a wide screen keeps its landing zoom", async () => {
    const { sim } = await renderVaults(ONE_VAULT, 50);
    for (const node of sim.nodes()) {
      expect(node.x * view.k + view.x).toBeGreaterThan(0);
      expect(node.x * view.k + view.x).toBeLessThan(390);
      expect(node.y * view.k + view.y).toBeGreaterThan(0);
      expect(node.y * view.k + view.y).toBeLessThan(640);
    }

    resizeTo(1200, 700, false);
    expect(view).toEqual({ x: 600, y: 350, k: 0.9 });
  });

  it("lays the field out again when the phone is turned, also after a tap", async () => {
    const { sim } = await renderVaults(EIGHT_VAULTS, 5);
    touch("touchstart", 1, 1);
    touch("touchend", 1, 1);

    resizeTo(800, 300);
    expect(columns(sim)).toBe(3);

    resizeTo(390, 640);
    expect(columns(sim)).toBe(2);
  });

  it("leaves the layout alone when the phone is turned after a pan, a note write included", async () => {
    const { sim, live } = await renderVaults(EIGHT_VAULTS, 5);
    touch("touchstart", 1, 1);
    touch("touchmove", 40, 60);
    touch("touchend", 40, 60);
    const zoom = view.k;

    resizeTo(800, 300);
    expect(columns(sim)).toBe(2);
    expect(view.k).toBe(zoom);

    live.graphs = EIGHT_VAULTS.map((vault) => graphFor(vault, 6));
    act(() => emitRevision(99));
    await waitFor(() => expect(sim.nodes()).toHaveLength(48));
    drawFrames();
    expect(columns(sim)).toBe(2);
    expect(view.k).toBe(zoom);
  });

  it("counts a click in a narrow window as a tap, and a drag as a pan", async () => {
    const { sim } = await renderVaults(EIGHT_VAULTS, 5);
    fireEvent.mouseDown(canvas(), { clientX: 1, clientY: 1, button: 0 });
    fireEvent.mouseUp(window, { clientX: 1, clientY: 1 });
    resizeTo(800, 300);
    expect(columns(sim)).toBe(3);

    fireEvent.mouseDown(canvas(), { clientX: 1, clientY: 1, button: 0 });
    fireEvent.mouseMove(window, { clientX: 30, clientY: 1, buttons: 1 });
    fireEvent.mouseUp(window, { clientX: 30, clientY: 1 });
    resizeTo(390, 640);
    expect(columns(sim)).toBe(3);
  });

  it("does not move the view under a finger that is still down", async () => {
    await renderVaults(EIGHT_VAULTS, 5);
    touch("touchstart", 1, 1);
    const held = view.k;
    resizeTo(390, 400);
    expect(view.k).toBe(held);
    touch("touchend", 1, 1);
    expect(view.k).toBeLessThan(held);
  });

  it("leaves the view to a tap on a wide screen, as before", async () => {
    narrow = false;
    screenSize = { w: 1200, h: 800 };
    await renderVaults(EIGHT_VAULTS, 5);
    touch("touchstart", 1, 1);
    touch("touchend", 1, 1);
    const zoom = view.k;
    resizeTo(1000, 500);
    expect(view.k).toBe(zoom);
  });

  it("keeps every cluster on its center when a Vault answers late", async () => {
    const { sim, live } = await renderVaults(EIGHT_VAULTS, 5);
    live.graphs = EIGHT_VAULTS.map((vault, i) =>
      graphFor(vault, i === 7 ? 90 : 5),
    );
    act(() => emitRevision(99));
    await waitFor(() => expect(sim.nodes()).toHaveLength(125));
    drawFrames();
    for (const vault of EIGHT_VAULTS.slice(0, 7)) {
      const nodes = sim.nodes().filter((n) => n.vault_id === vault.vault_id);
      const meanY = nodes.reduce((sum, n) => sum + n.y, 0) / nodes.length;
      expect(Math.abs(meanY - (nodes[0].islandCy ?? NaN))).toBeLessThan(15);
    }
  });
});
