import { useCallback, useEffect, useRef, useState } from "react";
import { useNavigate } from "react-router-dom";
import { type Simulation } from "d3-force";

import { asReadFailure, readJson, type ReadFailure } from "../../api/apiError";
import { type VaultSlotState } from "../../app/vaultSlotLogic";
import { useVaultScope } from "../../hooks/useVaultScope";
import { useVaultCollection, useVaultProjection } from "../../vaults";
import {
  describeVaultsNotDrawn,
  joinWithAnd,
} from "../../lib/vaultParticipants";
import type {
  GraphData,
  GraphNode,
  VaultGraph,
  VaultParticipant,
  VaultReadProjection,
  VaultScope,
  VaultSummary,
} from "../../types";
import { StateBlock, UiButton } from "../ui";
import {
  buildIslandGraphs,
  buildSimulationGraph,
  circleInView,
  createGraphSimulation,
  createIslandSimulation,
  fitIslandField,
  fitNarrowGraph,
  fitNarrowIslandField,
  hitTest as hitTestNodes,
  hubThreshold,
  islandCaptionMetrics,
  islandCountLine,
  ISLAND_FIT_MAX_SCALE,
  LABEL_FONT_PX,
  layoutLabels,
  moveIslands,
  narrowIslandColumns,
  nodeKey,
  nodeRadius,
  nodeScreenRadius,
  normalizeWheelDelta,
  replaceSimulationGraph,
  segmentInView,
  settleSimulationSync,
  TOUCH_HIT_TARGET,
  worldViewport,
  type GraphIsland,
  type HitTarget,
  type SimLink,
  type SimNode,
  type Transform,
  type WorldRect,
} from "./graphSimulation";

/** Read fresh each time a simulation is (re)created rather than cached —
 * cheap, and the setting can change mid-session. */
function prefersReducedMotion(): boolean {
  return (
    window.matchMedia?.("(prefers-reduced-motion: reduce)").matches ?? false
  );
}

/** Whether the app is in its phone layout (the 920px of `useIsMobile` in
 * `App.tsx`), where the graph frames itself to the screen (#853). Read fresh
 * rather than through the hook: a rotation resizes the canvas before React has
 * rendered the hook's new answer. */
function isNarrowScreen(): boolean {
  return window.matchMedia?.("(max-width: 920px)").matches ?? false;
}

/** The view a graph lands in when it is not fitted: world origin at the centre
 * of the canvas, at the landing zoom. */
function landingView(width: number, height: number): Transform {
  return { x: width / 2, y: height / 2, k: ISLAND_FIT_MAX_SCALE };
}

/** Settles a freshly created simulation synchronously under reduced motion
 * (#147) — shared by both the plain and island simulation-setup paths below,
 * which otherwise only differ in how they build `nodes`/`links`. */
function activateSimulation(
  sim: Simulation<SimNode, SimLink>,
): Simulation<SimNode, SimLink> {
  if (prefersReducedMotion()) {
    settleSimulationSync(sim);
  }
  return sim;
}

/** Merges every participating Vault's graph component into the one
 * `GraphData` shape the simulation already renders. With exactly one
 * participant (a single-enabled-Vault instance, or any narrowed scope) this
 * is that participant's own graph, unchanged — byte-identical to today. With
 * more than one, nodes and edges are concatenated: edges never cross Vaults
 * (the API guarantees this), and every node/edge carries its own `vault_id`,
 * so the per-Vault island layout an accordion-equivalent treatment would give
 * is a later slice (#118) this ticket explicitly excludes. */
function mergeVaultGraphs(vaultGraphs: VaultGraph[]): GraphData {
  return {
    nodes: vaultGraphs.flatMap((vaultGraph) => vaultGraph.nodes),
    edges: vaultGraphs.flatMap((vaultGraph) => vaultGraph.edges),
  };
}

/** A refresh that says nothing new keeps the value React already holds, so a
 * collection revision that moved for an unrelated reason (another Vault's
 * index turn, a Git poll) re-runs no effect keyed on it (#336). */
function sameJson<T>(previous: T, next: T): T {
  return JSON.stringify(previous) === JSON.stringify(next) ? previous : next;
}

/** "X is still being indexed." / "X and Y are still being indexed." — the
 * empty-field wording while a Vault the graph drew nothing for is still
 * building its index (#336), so an empty canvas is never read as an empty
 * Vault. */
function describeVaultsStillIndexing(names: string[]): string {
  return `${joinWithAnd(names)} ${names.length === 1 ? "is" : "are"} still being indexed.`;
}

/** Words for a graph that drew no nodes at all (#336): every other surface
 * answers an empty result with a `StateBlock`, and a bare grid reads as
 * broken. Says why when it can — a Vault still indexing, or one that could
 * not be drawn — and otherwise that there are simply no notes yet. */
function describeEmptyGraph(
  scope: VaultScope,
  vaultGraphs: VaultGraph[],
  participants: VaultParticipant[],
  vaults: VaultSummary[],
): { title: string; description: string } {
  const participating = new Set(participants.map((p) => p.vault_id));
  const indexing = vaults
    .filter((v) => participating.has(v.vault_id) && v.search === "indexing")
    .map((v) => v.name);
  if (indexing.length > 0) {
    return {
      title: "Nothing to Draw Yet",
      description: describeVaultsStillIndexing(indexing),
    };
  }
  const drawn = new Set(vaultGraphs.map((vg) => vg.vault_id));
  const notDrawn = participants
    .filter((p) => !drawn.has(p.vault_id))
    .map((p) => p.vault_name);
  if (vaultGraphs.length === 0 && notDrawn.length > 0) {
    return {
      title: "Nothing to Draw",
      description: describeVaultsNotDrawn(notDrawn),
    };
  }
  return {
    title: "No Notes Yet",
    description:
      scope === "all" && vaultGraphs.length > 1
        ? "None of these Vaults has any notes yet. Notes and the links between them appear here as they are written."
        : "This Vault has no notes yet. Notes and the links between them appear here as they are written.",
  };
}

// ── helpers ───────────────────────────────────────────────────────────────────

function tagHue(tag: string): number {
  let hash = 0;
  for (let i = 0; i < tag.length; i++) {
    hash = tag.charCodeAt(i) + ((hash << 5) - hash);
  }
  return Math.abs(hash) % 360;
}

// An untagged node has no colour of its own: the canvas draws it in the
// theme's --muted, read with the other theme colours.
function nodeColor(tag: string, alpha = 1): string {
  const hue = tagHue(tag);
  return `hsla(${hue}, 60%, 58%, ${alpha})`;
}

function cssVar(name: string): string {
  return getComputedStyle(document.documentElement)
    .getPropertyValue(name)
    .trim();
}

interface ThemeColors {
  bg: string;
  paper: string;
  rule: string;
  ink: string;
  muted: string;
  hot: string;
  warn: string;
  err: string;
}

// getComputedStyle forces a synchronous style recalc, so the theme reads are
// resolved once here and cached — refreshed only when the theme changes
// rather than on every animation frame.
function readThemeColors(): ThemeColors {
  return {
    bg: cssVar("--bg"),
    paper: cssVar("--paper"),
    rule: cssVar("--rule"),
    ink: cssVar("--ink"),
    muted: cssVar("--muted"),
    hot: cssVar("--hot"),
    warn: cssVar("--warn-fg"),
    err: cssVar("--err-fg"),
  };
}

const ISLAND_ENCLOSURE_MARGIN = 40;

/** An island's enclosure radius: its settled layout radius, measured from live
 * node positions, plus a margin. */
function islandEnclosureRadius(island: GraphIsland): number {
  let maxDist = 0;
  for (const node of island.nodes) {
    const dist =
      Math.hypot(node.x - island.cx, node.y - island.cy) +
      nodeRadius(node.backlink_count);
    if (dist > maxDist) maxDist = dist;
  }
  return maxDist + ISLAND_ENCLOSURE_MARGIN;
}

/** The world rectangle around every node's circle. */
function nodeBounds(nodes: SimNode[]): WorldRect {
  const bounds = {
    minX: Infinity,
    minY: Infinity,
    maxX: -Infinity,
    maxY: -Infinity,
  };
  for (const node of nodes) {
    const r = nodeRadius(node.backlink_count);
    bounds.minX = Math.min(bounds.minX, node.x - r);
    bounds.minY = Math.min(bounds.minY, node.y - r);
    bounds.maxX = Math.max(bounds.maxX, node.x + r);
    bounds.maxY = Math.max(bounds.maxY, node.y + r);
  }
  return bounds;
}

/** Screen pixels drawn past each canvas edge, so a node or edge sliding in
 * from off screen does not pop into view. */
const VIEW_MARGIN_PX = 24;
const LABEL_FONT = `500 ${LABEL_FONT_PX}px "Inter Tight", system-ui, sans-serif`;
const captionNameFont = (px: number) =>
  `700 ${px}px "Bricolage Grotesque", system-ui, sans-serif`;
const captionCountFont = (px: number) =>
  `500 ${px}px "JetBrains Mono", "SF Mono", Menlo, monospace`;
/** Measured text widths kept before the cache starts over. */
const TEXT_WIDTH_CACHE_LIMIT = 5000;
/** How to open a note from its graph node. */
function notePath(node: SimNode): string {
  return `/v/${encodeURIComponent(node.vault_id)}/n/${node.slug}`;
}

/** What each key does to the keyboard selection (#648): a step through the
 * notes in title order, or a jump to either end. */
const KEY_STEPS: Record<string, 1 | -1 | "first" | "last"> = {
  ArrowRight: 1,
  ArrowDown: 1,
  ArrowLeft: -1,
  ArrowUp: -1,
  Home: "first",
  End: "last",
};
/** How far inside the canvas edges a note the keys land on must sit to count
 * as in view, and the strip along the bottom the "Open note" bar covers
 * (about 60px of bar and gap): a note there is brought to the centre. */
const KEY_VIEW_EDGE_PX = 24;
const KEY_VIEW_BOTTOM_PX = 80;
const TITLE_COLLATOR = new Intl.Collator(undefined, {
  numeric: true,
  sensitivity: "base",
});
function compareNodesForKeyboard(a: SimNode, b: SimNode): number {
  return (
    TITLE_COLLATOR.compare(a.title, b.title) ||
    TITLE_COLLATOR.compare(a.vault_id, b.vault_id) ||
    TITLE_COLLATOR.compare(a.slug, b.slug)
  );
}

interface RenderIsland extends GraphIsland {
  slot: VaultSlotState;
}

// ── component ─────────────────────────────────────────────────────────────────

export function GraphPage() {
  const navigate = useNavigate();
  const [scope] = useVaultScope();
  const {
    vaults,
    loading: loadingVaults,
    revision: collectionRevision,
  } = useVaultCollection();
  const vaultProjection = useVaultProjection();
  const wrapRef = useRef<HTMLDivElement>(null);
  const canvasRef = useRef<HTMLCanvasElement>(null);

  const [vaultGraphs, setVaultGraphs] = useState<VaultGraph[] | null>(null);
  const [participants, setParticipants] = useState<VaultParticipant[]>([]);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<ReadFailure | null>(null);
  const [allTags, setAllTags] = useState<string[]>([]);
  const [activeTags, setActiveTags] = useState<Set<string>>(new Set());
  const [nodeCount, setNodeCount] = useState(0);
  const [edgeCount, setEdgeCount] = useState(0);
  // Island mode is driven by how many Vaults actually answered, not by the
  // requested scope: a single-enabled-Vault instance under "all" is the same
  // picture as narrowed (#118's resolution), so it takes the plain path too.
  const [islandMode, setIslandMode] = useState(false);
  const [notDrawnVaultNames, setNotDrawnVaultNames] = useState<string[]>([]);

  // mutable state shared between render loop and event handlers
  const simNodesRef = useRef<SimNode[]>([]);
  const simLinksRef = useRef<SimLink[]>([]);
  const islandsRef = useRef<RenderIsland[]>([]);
  const transformRef = useRef({ x: 0, y: 0, k: 1 });
  // Island mode, and one Vault on a narrow screen (#853): fit the whole field
  // once the layout settles. Centring
  // world (0,0) at a fixed zoom framed a single component fine, but a grid of
  // islands is as wide as the grid, so the landing view cropped the field and
  // "zoom out to see the rest" became a thing you had to guess at. Cleared the
  // moment the reader takes the view, since a fit that fights a deliberate pan
  // is worse than no fit at all.
  const pendingFitRef = useRef(false);
  const viewInitialisedRef = useRef(false);
  // Columns the live island field is laid out in: undefined for the square
  // grid of a wide screen, a number on a narrow, upright one (#853).
  const columnsRef = useRef<number | undefined>(undefined);
  // Whether the reader has panned, zoomed, or dragged since the current layout
  // was built. A resize re-fits the view only while this is false.
  const viewTouchedRef = useRef(false);
  // The canvas's last CSS size, so a resize can keep the world point at the
  // centre of the view where it is instead of pinning the old pixel offset.
  const lastSizeRef = useRef<{ w: number; h: number } | null>(null);
  // Which layout the live simulation holds (scope and island mode). A data
  // refresh within it updates the simulation in place; only a change of
  // layout builds a new one and resets the view (#336).
  const layoutKeyRef = useRef<string | null>(null);
  const hoveredRef = useRef<SimNode | null>(null);
  const selectedRef = useRef<SimNode | null>(null);
  const activeTagsRef = useRef<Set<string>>(new Set());
  const lastClickKeyRef = useRef<string | null>(null);
  const rafRef = useRef<number>(0);
  const runningRef = useRef(false);
  // Hub threshold for the node list it was computed from: sorting every
  // backlink count each frame was part of the per-frame cost (#337).
  const hubCacheRef = useRef<{ nodes: SimNode[] | null; min: number }>({
    nodes: null,
    min: 0,
  });
  // Text widths by font and text (#337).
  const textWidthsRef = useRef(new Map<string, number>());
  const themeColorsRef = useRef<ThemeColors | null>(null);
  if (themeColorsRef.current === null)
    themeColorsRef.current = readThemeColors();
  const simRef = useRef<Simulation<SimNode, SimLink> | null>(null);
  const dragRef = useRef<{
    node: SimNode;
    startX: number;
    startY: number;
  } | null>(null);
  const panRef = useRef<{
    startX: number;
    startY: number;
    ox: number;
    oy: number;
  } | null>(null);
  const zoomAnimRef = useRef<{
    targetK: number;
    cx: number;
    cy: number;
  } | null>(null);
  const pinchRef = useRef<{ dist: number; cx: number; cy: number } | null>(
    null,
  );

  // keep activeTagsRef in sync
  useEffect(() => {
    activeTagsRef.current = activeTags;
  }, [activeTags]);

  // ── data fetch ──────────────────────────────────────────────────────────────

  // The collection revision the loaded graph reflects, from the envelope. A
  // note write anywhere moves the revision, and the graph re-reads then so the
  // note appears; the layout effect below folds the answer into the live
  // simulation rather than rebuilding it (#336).
  const loadedRevisionRef = useRef<number | null>(null);
  const loadInFlightRef = useRef<Promise<void> | null>(null);
  const scopeControllerRef = useRef<AbortController | null>(null);
  const graphRequestRef = useRef(0);

  const loadGraph = useCallback(
    async (signal: AbortSignal, background: boolean) => {
      const request = ++graphRequestRef.current;
      const isCurrent = () =>
        !signal.aborted && request === graphRequestRef.current;
      if (!background) {
        setLoading(true);
        setError(null);
      }
      try {
        const projection = await readJson<VaultReadProjection<VaultGraph[]>>(
          `/api/v1/vaults/${encodeURIComponent(scope)}/graph`,
          "Graph fetch failed",
          { signal },
        );
        if (!isCurrent()) return;

        loadedRevisionRef.current = projection.collection_revision;
        setError(null);
        setVaultGraphs((prev) => sameJson(prev, projection.data));
        setParticipants((prev) => sameJson(prev, projection.participants));

        const nodes = projection.data.flatMap((vg) => vg.nodes);
        setNodeCount(nodes.length);
        setEdgeCount(
          projection.data.reduce((sum, vg) => sum + vg.edges.length, 0),
        );

        const tags = Array.from(
          new Set(
            nodes
              .map((n: GraphNode) => n.primary_tag)
              .filter((t): t is string => t !== null),
          ),
        ).sort();
        setAllTags((prev) => sameJson(prev, tags));
      } catch (err) {
        // A background refresh that fails keeps the graph already on screen:
        // the next revision retries, and replacing a working picture with an
        // error block for a transient miss is worse than a moment's lag.
        // With no graph on screen it is the page's only answer: it has
        // superseded the first read, whose own failure went unsaid (#845).
        if (isCurrent() && (!background || loadedRevisionRef.current === null))
          setError(asReadFailure(err, "Failed to load graph"));
      } finally {
        if (isCurrent()) setLoading(false);
      }
    },
    [scope],
  );

  useEffect(() => {
    const controller = new AbortController();
    scopeControllerRef.current = controller;
    loadedRevisionRef.current = null;
    // Another scope's graph is a different layout; drop it rather than
    // briefly laying out the old data under the new scope.
    setVaultGraphs(null);
    const running = loadGraph(controller.signal, false);
    loadInFlightRef.current = running;
    return () => controller.abort();
  }, [loadGraph]);

  const tryAgain = () => {
    const controller = scopeControllerRef.current;
    if (!controller || controller.signal.aborted) return;
    loadInFlightRef.current = loadGraph(controller.signal, false);
  };

  useEffect(() => {
    if (collectionRevision === null) return;
    void (async () => {
      // A read already open may be about to answer at exactly this revision.
      await loadInFlightRef.current;
      const controller = scopeControllerRef.current;
      if (
        !controller ||
        controller.signal.aborted ||
        loadedRevisionRef.current === collectionRevision
      )
        return;
      const running = loadGraph(controller.signal, true);
      loadInFlightRef.current = running;
      await running;
    })();
  }, [loadGraph, collectionRevision]);

  // ── hit test ────────────────────────────────────────────────────────────────

  const hitTest = useCallback(
    (cx: number, cy: number, target?: HitTarget): SimNode | null =>
      hitTestNodes(simNodesRef.current, transformRef.current, cx, cy, target),
    [],
  );

  // The selected note, mirrored into state for the "Open note" bar (#337);
  // `selectedRef` stays the render loop's source.
  const [selectedNote, setSelectedNote] = useState<{
    node: SimNode;
    title: string;
  } | null>(null);
  const select = useCallback((node: SimNode | null) => {
    selectedRef.current = node;
    setSelectedNote(node ? { node, title: node.title } : null);
  }, []);

  // ── text measuring ──────────────────────────────────────────────────────────

  const measureText = useCallback((font: string, text: string): number => {
    const widths = textWidthsRef.current;
    const key = `${font}\n${text}`;
    let width = widths.get(key);
    if (width === undefined) {
      const ctx = canvasRef.current?.getContext("2d");
      if (!ctx) return 0;
      if (widths.size > TEXT_WIDTH_CACHE_LIMIT) widths.clear();
      const previousFont = ctx.font;
      ctx.font = font;
      width = ctx.measureText(text).width;
      ctx.font = previousFont;
      widths.set(key, width);
    }
    return width;
  }, []);

  /** Width of an island's caption at zoom `k`. Measured at the two ends of the
   * caption's size range and scaled from the wider, so the zoom of every frame
   * does not add its own measurements. */
  const captionWidth = useCallback(
    (name: string, countText: string, k: number): number => {
      const { nameSize, countSize } = islandCaptionMetrics(k);
      const small = islandCaptionMetrics(0);
      const large = islandCaptionMetrics(1);
      const perPx = (font: (px: number) => string, text: string, at: number) =>
        measureText(font(at), text) / at;
      return Math.max(
        nameSize *
          Math.max(
            perPx(captionNameFont, name, small.nameSize),
            perPx(captionNameFont, name, large.nameSize),
          ),
        countSize *
          Math.max(
            perPx(captionCountFont, countText, small.countSize),
            perPx(captionCountFont, countText, large.countSize),
          ),
      );
    },
    [measureText],
  );

  // ── canvas rendering ────────────────────────────────────────────────────────

  const render = useCallback(() => {
    const canvas = canvasRef.current;
    if (!canvas) return;
    const ctx = canvas.getContext("2d");
    if (!ctx) return;

    const dpr = window.devicePixelRatio || 1;

    // Sync physical canvas buffer to its CSS layout dimensions on every frame.
    // This is more reliable than the ResizeObserver alone when the height
    // chain is established after the observer's first fire.
    const cssW = canvas.clientWidth;
    const cssH = canvas.clientHeight;
    if (cssW > 0 && cssH > 0) {
      const needW = Math.round(cssW * dpr);
      const needH = Math.round(cssH * dpr);
      if (canvas.width !== needW || canvas.height !== needH) {
        canvas.width = needW;
        canvas.height = needH;
      }
    }

    // Animate zoom — lerp in log-space each frame so speed is perceptually even.
    if (zoomAnimRef.current) {
      const anim = zoomAnimRef.current;
      const t = transformRef.current;
      const logCurrent = Math.log(t.k);
      const logTarget = Math.log(anim.targetK);
      const diff = logTarget - logCurrent;
      const newK =
        Math.abs(diff) < 0.0008
          ? ((zoomAnimRef.current = null), anim.targetK)
          : Math.exp(logCurrent + diff * 0.18);
      transformRef.current = {
        k: newK,
        x: anim.cx - ((anim.cx - t.x) / t.k) * newK,
        y: anim.cy - ((anim.cy - t.y) / t.k) * newK,
      };
    }

    const W = canvas.width / dpr;
    const H = canvas.height / dpr;
    ctx.save();
    ctx.scale(dpr, dpr);

    const { x, y, k } = transformRef.current;
    const activeTags = activeTagsRef.current;
    const hovered = hoveredRef.current;
    const selected = selectedRef.current;

    // theme colors — cached; refreshed only on theme change, not per frame
    const theme = themeColorsRef.current ?? readThemeColors();
    const bgColor = theme.bg;
    const paperColor = theme.paper;
    const ruleColor = theme.rule;
    const inkColor = theme.ink;
    const mutedColor = theme.muted;
    const hotColor = theme.hot;

    // clear
    ctx.fillStyle = bgColor;
    ctx.fillRect(0, 0, W, H);

    // subtle grid
    ctx.save();
    ctx.strokeStyle = ruleColor;
    ctx.lineWidth = 0.5;
    ctx.globalAlpha = 0.4;
    const gridStep = 40 * k;
    const gridOffX = ((x % gridStep) + gridStep) % gridStep;
    const gridOffY = ((y % gridStep) + gridStep) % gridStep;
    for (let gx = gridOffX; gx < W; gx += gridStep) {
      ctx.beginPath();
      ctx.moveTo(gx, 0);
      ctx.lineTo(gx, H);
      ctx.stroke();
    }
    for (let gy = gridOffY; gy < H; gy += gridStep) {
      ctx.beginPath();
      ctx.moveTo(0, gy);
      ctx.lineTo(W, gy);
      ctx.stroke();
    }
    ctx.restore();

    const nodes = simNodesRef.current;
    const links = simLinksRef.current;

    // Only what is on screen is drawn or labelled (#337). Zooming in used to
    // make a frame strictly more expensive, since every node, edge and label
    // candidate in the graph was still processed.
    const view = worldViewport(transformRef.current, W, H, VIEW_MARGIN_PX);

    // determine which nodes are "visible" based on tag filter
    const isVisible = (node: SimNode) => {
      if (activeTags.size === 0) return true;
      return node.primary_tag !== null && activeTags.has(node.primary_tag);
    };

    // Nodes connected to the selection, by identity: a refresh keeps the node
    // objects (#336), and edges never cross Vaults.
    const connected = new Set<SimNode>();
    if (selected) {
      connected.add(selected);
      for (const link of links) {
        if (link.source === selected) connected.add(link.target);
        if (link.target === selected) connected.add(link.source);
      }
    }

    ctx.save();
    ctx.translate(x, y);
    ctx.scale(k, k);

    // ── island enclosures (#143) — drawn under edges/nodes, at the settled
    // layout radius (recomputed every frame from live node positions) plus a
    // margin. World-space sizing throughout: unlike node labels and island
    // captions below, this is canvas furniture that scales with zoom rather
    // than staying a constant screen size (#118's resolution).
    const islands = islandsRef.current;
    const islandRadii = new Map<string, number>();
    if (islands.length > 0) {
      ctx.save();
      ctx.setLineDash([6, 5]);
      ctx.strokeStyle = ruleColor;
      ctx.lineWidth = 1.5;
      ctx.globalAlpha = 0.7;
      for (const island of islands) {
        const radius = islandEnclosureRadius(island);
        islandRadii.set(island.vaultId, radius);
        if (!circleInView(view, island.cx, island.cy, radius)) continue;
        ctx.beginPath();
        ctx.arc(island.cx, island.cy, radius, 0, Math.PI * 2);
        ctx.stroke();
      }
      ctx.restore();
    }

    // draw edges
    for (const link of links) {
      const src = link.source;
      const tgt = link.target;
      if (!segmentInView(view, src.x, src.y, tgt.x, tgt.y)) continue;
      const srcVis = isVisible(src);
      const tgtVis = isVisible(tgt);
      const onSelection =
        selected !== null && connected.has(src) && connected.has(tgt);

      let alpha = 0.18;
      let color = mutedColor;

      if (selected) {
        if (onSelection) {
          alpha = 0.55;
          color = hotColor;
        } else alpha = 0.04;
      } else if (hovered) {
        if (src === hovered || tgt === hovered) {
          alpha = 0.6;
          color = hotColor;
        } else {
          alpha = 0.06;
        }
      }

      if (!srcVis || !tgtVis) alpha *= 0.2;

      ctx.beginPath();
      ctx.moveTo(src.x, src.y);
      ctx.lineTo(tgt.x, tgt.y);
      ctx.strokeStyle = color;
      ctx.globalAlpha = alpha;
      ctx.lineWidth = onSelection ? 1.5 / k : 1 / k;
      ctx.stroke();
    }
    ctx.globalAlpha = 1;

    // draw nodes — never smaller than a couple of screen pixels, so a field
    // framed well below 1x still shows its notes (#337)
    const onScreen: SimNode[] = [];
    for (const node of nodes) {
      const r = nodeScreenRadius(node.backlink_count, k) / k;
      if (!circleInView(view, node.x, node.y, r)) continue;
      const vis = isVisible(node);
      if (vis) onScreen.push(node);
      const isHovered = node === hovered;
      const isSelected = node === selected;
      const isConnected = connected.has(node);

      let alpha = vis ? 1 : 0.15;
      if (selected && !isConnected) alpha = vis ? 0.2 : 0.06;

      const color = node.primary_tag ? nodeColor(node.primary_tag) : mutedColor;

      ctx.globalAlpha = alpha;

      // glow for hovered/selected
      if (isHovered || isSelected) {
        ctx.beginPath();
        ctx.arc(node.x, node.y, r + 5 / k, 0, Math.PI * 2);
        ctx.fillStyle = color;
        ctx.globalAlpha = alpha * 0.2;
        ctx.fill();
        ctx.globalAlpha = alpha;
      }

      // node fill
      ctx.beginPath();
      ctx.arc(node.x, node.y, r, 0, Math.PI * 2);
      ctx.fillStyle = color;
      ctx.fill();

      // node border
      ctx.strokeStyle = isSelected
        ? hotColor
        : isHovered
          ? inkColor
          : paperColor;
      ctx.lineWidth = (isSelected || isHovered ? 2 : 1) / k;
      ctx.globalAlpha = isHovered || isSelected ? 1 : alpha * 0.6;
      ctx.stroke();
      ctx.globalAlpha = 1;
    }

    // Back to screen space: labels and captions keep one size at every zoom.
    ctx.restore();

    // ── node labels — at most a fixed budget, placed on a screen-space
    // occupancy grid, with widths measured once per title (#337).
    const hubCache = hubCacheRef.current;
    if (hubCache.nodes !== nodes) {
      hubCache.nodes = nodes;
      hubCache.min = hubThreshold(nodes);
    }
    const forced: SimNode[] = [];
    if (hovered) forced.push(hovered);
    if (selected && selected !== hovered) forced.push(selected);

    // Where each caption goes: drawn after the labels, but on a narrow screen
    // the labels keep off them (#853).
    const caption = islandCaptionMetrics(k);
    const captions = islands.map((island) => {
      const countY =
        (island.cy - (islandRadii.get(island.vaultId) ?? 0)) * k +
        y -
        caption.gap;
      return {
        island,
        line: islandCountLine(island.slot, island.nodeCount),
        sx: island.cx * k + x,
        countY,
        nameY: countY - caption.lineHeight,
      };
    });
    const narrow = isNarrowScreen();

    ctx.font = LABEL_FONT;
    ctx.textAlign = "center";
    ctx.textBaseline = "top";
    const placements = layoutLabels({
      nodes: onScreen,
      forced,
      transform: transformRef.current,
      hubMinBacklinks: hubCache.min,
      measure: (text) => measureText(LABEL_FONT, text),
      ...(narrow && {
        clearSpotsOnly: {
          width: W,
          height: H,
          avoid: captions.map(({ island, line, sx, countY, nameY }) => {
            const width = captionWidth(island.vaultName, line.text, k);
            const top = nameY - caption.nameSize;
            return { x: sx - width / 2, y: top, width, height: countY - top };
          }),
        },
      }),
    });
    ctx.lineWidth = 1;
    for (const label of placements) {
      const isSel = label.node === selected;
      const isHov = label.node === hovered;
      ctx.globalAlpha = isSel ? 1 : isHov ? 0.95 : 0.75;
      ctx.fillStyle = paperColor;
      ctx.fillRect(label.x, label.y, label.width, label.height);
      ctx.strokeStyle = ruleColor;
      ctx.strokeRect(label.x, label.y, label.width, label.height);
      ctx.fillStyle = isSel ? hotColor : inkColor;
      ctx.fillText(label.text, label.textX, label.textY);
    }
    ctx.globalAlpha = 1;

    // ── island captions (#143) — inert: drawn on canvas, not a DOM element,
    // so clicking one does nothing. Vault name in display ink over a mono
    // count line; the count line takes the condition word and its ink when
    // the Vault is not healthy (#116/#139's slot vocabulary reused verbatim).
    // Drawn in screen space (#337) at `islandCaptionMetrics(k)`, which keeps
    // them legible however far the field is zoomed out.
    if (islands.length > 0) {
      ctx.textAlign = "center";
      ctx.textBaseline = "alphabetic";
      for (const { island, line, sx, countY, nameY } of captions) {
        if (countY < 0 || nameY - caption.nameSize > H || sx < -W || sx > W * 2)
          continue;

        ctx.font = captionNameFont(caption.nameSize);
        ctx.fillStyle = inkColor;
        ctx.fillText(island.vaultName, sx, nameY);

        // "49 notes", not a bare "49": the caption floats in open canvas with
        // no column header or neighbouring label to say what the figure counts,
        // unlike the sidebar slot this vocabulary came from, where the row it
        // sits on supplies that. A condition word, or `indexing` for a Vault
        // whose index is still building, replaces it outright (#337).
        ctx.font = captionCountFont(caption.countSize);
        ctx.fillStyle =
          line.tone === "error"
            ? theme.err
            : line.tone === "warn"
              ? theme.warn
              : mutedColor;
        ctx.fillText(line.text, sx, countY);
      }
    }

    ctx.restore();
  }, [captionWidth, measureText]);

  // ── animation loop ───────────────────────────────────────────────────────────

  // Draw one frame and keep looping only while something is actually moving
  // (simulation still warm, an animated zoom, or an active drag/pan/pinch).
  // Once everything settles the rAF loop stops entirely instead of spinning a
  // core at 60fps forever; interaction handlers call requestRender() to wake it.
  /**
   * Frame every island: the union of each enclosure (settled radius plus its
   * margin) and the caption stack above it, since a caption clipped by the
   * viewport edge is exactly as unreadable as a missing island. Runs off live
   * node positions, so it can only be called once the layout has settled —
   * the enclosure radius does not exist until then.
   *
   * On a narrow screen one Vault's graph is framed whole too (#853); on a wide
   * one it keeps the landing view.
   */
  const frameView = useCallback(() => {
    const islands = islandsRef.current;
    const canvas = canvasRef.current;
    if (!canvas) return;
    const W = canvas.clientWidth;
    const H = canvas.clientHeight;
    if (W === 0 || H === 0) return;
    // The canvas-resize effect is declared after the simulation effect, so its
    // first pass would otherwise re-centre at a fixed zoom and undo this fit.
    viewInitialisedRef.current = true;

    const narrow = isNarrowScreen();
    if (islands.length === 0) {
      const nodes = simNodesRef.current;
      transformRef.current =
        narrow && nodes.length > 0
          ? fitNarrowGraph(nodeBounds(nodes), W, H)
          : landingView(W, H);
      return;
    }
    if (narrow) {
      transformRef.current = fitNarrowIslandField(
        islands.map((island) => {
          const { text } = islandCountLine(island.slot, island.nodeCount);
          return {
            cx: island.cx,
            cy: island.cy,
            radius: islandEnclosureRadius(island),
            captionWidth: (k) => captionWidth(island.vaultName, text, k),
          };
        }),
        W,
        H,
      );
      return;
    }

    let minX = Infinity;
    let minY = Infinity;
    let maxX = -Infinity;
    let maxY = -Infinity;
    for (const island of islands) {
      const radius = islandEnclosureRadius(island);
      minX = Math.min(minX, island.cx - radius);
      maxX = Math.max(maxX, island.cx + radius);
      minY = Math.min(minY, island.cy - radius);
      maxY = Math.max(maxY, island.cy + radius);
    }
    if (!Number.isFinite(minX) || !Number.isFinite(minY)) return;

    transformRef.current = fitIslandField({ minX, minY, maxX, maxY }, W, H);
  }, [captionWidth]);

  const requestRender = useCallback(() => {
    if (runningRef.current) return;
    runningRef.current = true;
    const tick = () => {
      render();
      const sim = simRef.current;
      const simActive = !!sim && sim.alpha() > sim.alphaMin();
      // Keep the field framed for every frame of the settle rather than
      // snapping once at the end: `alphaDecay(0.02)` leaves the layout warm for
      // roughly six seconds, and a view that jumps that long after you arrive
      // reads as the page glitching. Islands start grid-placed, so each re-fit
      // is a small correction and the whole field stays on screen throughout.
      // Stops the moment the layout settles or the reader takes the view.
      // A finger or button held down pauses it: the view must not move under it.
      const held =
        dragRef.current !== null ||
        panRef.current !== null ||
        pinchRef.current !== null;
      if (pendingFitRef.current && !held) {
        frameView();
        if (!simActive) pendingFitRef.current = false;
        render();
      }
      const busy = simActive || zoomAnimRef.current !== null || held;
      if (busy) {
        rafRef.current = requestAnimationFrame(tick);
      } else {
        runningRef.current = false;
      }
    };
    rafRef.current = requestAnimationFrame(tick);
  }, [render, frameView]);

  /** Columns for an island field on the canvas as it is now (#853). */
  const columnsFor = useCallback(
    (
      vaults: { vaultName: string; nodeCount: number }[],
    ): number | undefined => {
      const W = canvasRef.current?.clientWidth ?? 0;
      const H = canvasRef.current?.clientHeight ?? 0;
      if (!isNarrowScreen() || W === 0 || W >= H) return undefined;
      return narrowIslandColumns(
        vaults.map(({ vaultName, nodeCount }) => {
          const { text } = islandCountLine(
            { kind: "count", count: nodeCount },
            nodeCount,
          );
          return {
            nodeCount,
            captionWidth: (k) => captionWidth(vaultName, text, k),
          };
        }),
        W,
        H,
      );
    },
    [captionWidth],
  );

  /** Lay out and frame the graph for the canvas as it is now, unless the
   * reader has moved or zoomed the view themselves. */
  const reframe = useCallback(() => {
    if (viewTouchedRef.current) return;
    pendingFitRef.current = true;
    const sim = simRef.current;
    const islands = islandsRef.current;
    if (!sim || islands.length === 0) return;
    const columns = columnsFor(islands);
    if (columns === columnsRef.current) return;
    columnsRef.current = columns;
    moveIslands(islands, columns);
    replaceSimulationGraph(sim, simNodesRef.current, simLinksRef.current);
    if (prefersReducedMotion()) settleSimulationSync(sim);
    else sim.restart();
  }, [columnsFor]);

  // ── simulation setup ─────────────────────────────────────────────────────────

  // Island mode is a property of the instance — under "all" scope with more
  // than one *enabled* Vault — not of how many happened to answer this
  // particular read. A Vault going down doesn't collapse the shape back to
  // plain: it stays an island field with one fewer island and a line naming
  // the gap (#118's resolution: "no threshold, no fallback"). A genuine
  // single-Vault instance, or any narrowed scope, is always the byte-identical
  // plain single-graph path instead.
  const islandModeWanted = scope === "all" && vaults.length > 1;
  // The layout reads only the Vaults' order, never their status: keyed on the
  // whole list, every index turn and Git poll anywhere re-ran it (#336).
  const vaultOrderKey = vaults.map((v) => v.vault_id).join("\n");

  // Waits on vault discovery too so islands can be ordered in one pass — the
  // same trade-off StatsPage makes, and #143's layout has nothing sensible to
  // draw before both are in anyway.
  //
  // A new graph for the layout already on screen (a note written, a link
  // added) is folded into the live simulation: surviving notes keep their node
  // objects and positions, new ones arrive beside a neighbour, and the view is
  // left where the reader put it (#336). Only a change of scope or island mode
  // builds a new simulation and re-frames the view.
  useEffect(() => {
    if (!vaultGraphs || loadingVaults) return;

    const vaultOrder = new Map(
      vaultOrderKey.split("\n").map((id, i) => [id, i] as const),
    );
    const ordered = [...vaultGraphs].sort(
      (a, b) =>
        (vaultOrder.get(a.vault_id) ?? 0) - (vaultOrder.get(b.vault_id) ?? 0),
    );
    setIslandMode(islandModeWanted);

    const layoutKey = `${scope}\n${String(islandModeWanted)}`;
    const liveSim = simRef.current;
    const refresh = liveSim !== null && layoutKeyRef.current === layoutKey;
    layoutKeyRef.current = layoutKey;
    const previous = refresh
      ? new Map(simNodesRef.current.map((n) => [nodeKey(n), n]))
      : undefined;

    // Nodes live in world space centred at (0,0). The canvas transform maps
    // world (0,0) → canvas centre. Do NOT use canvas pixel dimensions here —
    // using them caused a double-shift that put every node off-screen.
    let islands: GraphIsland[] = [];
    let nodes: SimNode[];
    let links: SimLink[];
    if (islandModeWanted) {
      // A view the reader has moved keeps its columns (#853).
      const viewKept = refresh && viewTouchedRef.current;
      const columns = viewKept
        ? columnsRef.current
        : columnsFor(
            ordered.map((vaultGraph) => ({
              vaultName: vaultGraph.vault_name,
              nodeCount: vaultGraph.nodes.length,
            })),
          );
      columnsRef.current = columns;
      ({ islands, nodes, links } = buildIslandGraphs(ordered, {
        columns,
        carryNodes: isNarrowScreen() && !viewKept,
        previous,
      }));
    } else {
      ({ nodes, links } = buildSimulationGraph(mergeVaultGraphs(ordered), {
        previous,
      }));
    }
    simNodesRef.current = nodes;
    simLinksRef.current = links;
    // Captions are filled by the effect below, which runs in this same commit;
    // until then an island keeps the caption it already had.
    const slots = new Map(
      islandsRef.current.map((island) => [island.vaultId, island.slot]),
    );
    islandsRef.current = islands.map((island) => ({
      ...island,
      slot: slots.get(island.vaultId) ?? {
        kind: "count",
        count: island.nodeCount,
      },
    }));

    // A note that left the graph can no longer be hovered or selected. One
    // that stayed is carried over to its live node object, which the render
    // pass and a tap on the selected note compare by identity (#337); a new
    // layout builds new objects for the same notes. The bar also follows a
    // rename.
    const liveByKey = new Map(nodes.map((n) => [nodeKey(n), n]));
    if (hoveredRef.current)
      hoveredRef.current = liveByKey.get(nodeKey(hoveredRef.current)) ?? null;
    if (selectedRef.current)
      select(liveByKey.get(nodeKey(selectedRef.current)) ?? null);

    if (refresh && liveSim) {
      replaceSimulationGraph(liveSim, nodes, links);
      if (prefersReducedMotion()) settleSimulationSync(liveSim);
      else liveSim.restart();
      // On a narrow screen a field that grew is framed again, or a Vault that
      // answers late would land off the screen's edge (#853).
      if (isNarrowScreen() && !viewTouchedRef.current)
        pendingFitRef.current = true;
      requestRender();
      return;
    }

    // A new layout: centre the world origin on the canvas. The canvas is
    // already sized by the ResizeObserver so clientWidth/Height are reliable.
    const canvas = canvasRef.current;
    const W = canvas?.clientWidth ?? 800;
    const H = canvas?.clientHeight ?? 600;
    transformRef.current = landingView(W, H);
    viewTouchedRef.current = false;

    liveSim?.stop();
    const sim = islandModeWanted
      ? createIslandSimulation(nodes, links)
      : createGraphSimulation(nodes, links);
    simRef.current = activateSimulation(sim);
    pendingFitRef.current = islandModeWanted || isNarrowScreen();
    // Reduced motion settles synchronously, so the layout is already final and
    // there is no later frame to fit on — frame it now and paint once.
    if (pendingFitRef.current && sim.alpha() <= sim.alphaMin()) {
      pendingFitRef.current = false;
      frameView();
    }
    requestRender();
  }, [
    vaultGraphs,
    loadingVaults,
    scope,
    islandModeWanted,
    vaultOrderKey,
    requestRender,
    frameView,
    columnsFor,
    select,
  ]);

  // The simulation outlives data refreshes, so it is stopped on unmount only.
  // Under StrictMode's mount-unmount-mount the layout effect above takes the
  // refresh path on its second run and restarts it.
  useEffect(
    () => () => {
      simRef.current?.stop();
    },
    [],
  );

  // Island captions and the "could not be drawn" line follow the Vaults'
  // status, which moves on every index turn and Git poll. They are written
  // onto the live islands in place and repainted, never by rebuilding the
  // layout (#336).
  useEffect(() => {
    if (!vaultGraphs || loadingVaults) return;

    const vaultOrder = new Map(vaults.map((v, i) => [v.vault_id, i]));
    const vaultById = new Map(vaults.map((v) => [v.vault_id, v]));
    // Same node objects, new caption slots: nothing here moves the layout.
    islandsRef.current = islandsRef.current.map((island) => {
      const vault = vaultById.get(island.vaultId);
      // The island's own node count is the count source here — the graph
      // reports what it drew, not what the Vault holds.
      const slot: VaultSlotState = vault
        ? vaultProjection.slotFor(vault, island.nodeCount)
        : { kind: "count", count: island.nodeCount };
      return { ...island, slot };
    });

    // A Vault absent from the response (unavailable — never a fresh-but-
    // stale participant, which still contributes its component) draws no
    // island and is named instead (#118's resolution).
    const drawnIds = new Set(vaultGraphs.map((vg) => vg.vault_id));
    const missingNames = participants
      .filter((p) => !drawnIds.has(p.vault_id))
      .sort(
        (a, b) =>
          (vaultOrder.get(a.vault_id) ?? 0) - (vaultOrder.get(b.vault_id) ?? 0),
      )
      .map((p) => p.vault_name);
    setNotDrawnVaultNames((prev) =>
      sameJson(prev, islandModeWanted ? missingNames : []),
    );
    requestRender();
  }, [
    vaultGraphs,
    vaults,
    vaultProjection,
    loadingVaults,
    participants,
    islandModeWanted,
    requestRender,
  ]);

  // ── canvas resize ───────────────────────────────────────────────────────────

  useEffect(() => {
    const canvas = canvasRef.current;
    const wrap = wrapRef.current;
    if (!canvas || !wrap) return;

    const resize = () => {
      const dpr = window.devicePixelRatio || 1;
      const rect = wrap.getBoundingClientRect();
      if (rect.width === 0 || rect.height === 0) return;
      canvas.width = Math.round(rect.width * dpr);
      canvas.height = Math.round(rect.height * dpr);
      canvas.style.width = `${rect.width}px`;
      canvas.style.height = `${rect.height}px`;
      const previousSize = lastSizeRef.current;
      lastSizeRef.current = { w: rect.width, h: rect.height };
      // Re-centre the world origin on first valid size so the graph is always
      // visible regardless of when the sim initialised. Tracked in a ref, not a
      // local: this effect re-runs whenever `requestRender` changes identity,
      // and a local flag reset to false there, re-centring at a fixed zoom and
      // discarding both the island fit and any view the reader had set.
      if (!viewInitialisedRef.current) {
        viewInitialisedRef.current = true;
        transformRef.current = landingView(rect.width, rect.height);
      } else if (
        previousSize &&
        (previousSize.w !== rect.width || previousSize.h !== rect.height)
      ) {
        // The transform is in canvas pixels, so without this a rotation or a
        // sidebar drag leaves the field at the old geometry's offset — off
        // the new canvas's edge. Keep the world point at the centre of the
        // view at the centre (#336).
        transformRef.current = {
          ...transformRef.current,
          x: transformRef.current.x + (rect.width - previousSize.w) / 2,
          y: transformRef.current.y + (rect.height - previousSize.h) / 2,
        };
        zoomAnimRef.current = null;
        // A graph the reader has not framed themselves is re-fitted to the
        // new shape rather than left cropped, and on a narrow screen laid out
        // for it again (#853).
        reframe();
      }
      requestRender();
    };

    // A move to a display of another density leaves the CSS size alone, so
    // the ResizeObserver never fires and an idle render loop never re-sizes
    // the buffer. A `resolution` query matching the current ratio fires
    // `change` once the ratio moves; it is re-made at the new ratio each time.
    let dprQuery: MediaQueryList | null = null;
    const onDprChange = () => {
      watchDpr();
      resize();
    };
    const watchDpr = () => {
      dprQuery?.removeEventListener("change", onDprChange);
      dprQuery =
        window.matchMedia?.(
          `(resolution: ${window.devicePixelRatio || 1}dppx)`,
        ) ?? null;
      dprQuery?.addEventListener("change", onDprChange);
    };

    resize();
    watchDpr();
    const ro = new ResizeObserver(resize);
    ro.observe(wrap);
    return () => {
      ro.disconnect();
      dprQuery?.removeEventListener("change", onDprChange);
    };
  }, [requestRender, reframe]);

  // ── start render loop ────────────────────────────────────────────────────────

  useEffect(() => {
    requestRender();
    return () => {
      cancelAnimationFrame(rafRef.current);
      runningRef.current = false;
    };
  }, [requestRender]);

  // Refresh cached theme colors when the theme changes (data-theme attribute
  // for explicit themes, media query for the "auto" theme) and redraw once.
  useEffect(() => {
    const refresh = () => {
      themeColorsRef.current = readThemeColors();
      requestRender();
    };
    const mq = window.matchMedia("(prefers-color-scheme: dark)");
    const observer = new MutationObserver(refresh);
    observer.observe(document.documentElement, {
      attributes: true,
      attributeFilter: ["data-theme"],
    });
    mq.addEventListener("change", refresh);
    return () => {
      observer.disconnect();
      mq.removeEventListener("change", refresh);
    };
  }, [requestRender]);

  // Text widths measured before the web fonts arrived are the fallback face's;
  // measure again once they have (#337), and frame a narrow screen by them.
  useEffect(() => {
    let live = true;
    void document.fonts?.ready.then(() => {
      if (!live) return;
      textWidthsRef.current.clear();
      if (isNarrowScreen()) reframe();
      requestRender();
    });
    return () => {
      live = false;
    };
  }, [requestRender, reframe]);

  // Redraw when the tag filter changes (state only touches refs otherwise).
  useEffect(() => {
    requestRender();
  }, [activeTags, requestRender]);

  // ── mouse/touch events ───────────────────────────────────────────────────────

  useEffect(() => {
    const canvas = canvasRef.current;
    if (!canvas) return;

    const getPos = (e: MouseEvent) => {
      const rect = canvas.getBoundingClientRect();
      return { cx: e.clientX - rect.left, cy: e.clientY - rect.top };
    };

    // The one way a drag or pan ends, whatever ended it (#336). A dragged node
    // is pinned (`fx`/`fy`) and the simulation held warm (`alphaTarget`); an
    // exit that skipped this left the node frozen and the layout never
    // cooling, so both the render loop and d3's timer ran at 60fps until the
    // page was left.
    const releaseDrag = () => {
      const drag = dragRef.current;
      dragRef.current = null;
      panRef.current = null;
      if (drag) {
        drag.node.fx = null;
        drag.node.fy = null;
        simRef.current?.alphaTarget(0).restart();
      }
    };

    // The reader has taken the view: cancel any pending auto-fit, and stop
    // re-fitting on resize until the next layout.
    const takeView = () => {
      pendingFitRef.current = false;
      viewTouchedRef.current = true;
    };

    // A press takes the view at once on a wide screen. On a narrow one only a
    // press that moves does, past the slop each pointer's own click or tap test
    // allows: a tap neither pans nor zooms (#853).
    const pressView = () => {
      if (!isNarrowScreen()) takeView();
    };
    const CLICK_SLOP_PX = 4;
    const TAP_SLOP_PX = 8;
    const leftSlop = (
      from: { startX: number; startY: number },
      at: { cx: number; cy: number },
      slopPx: number,
    ) =>
      Math.abs(at.cx - from.startX) > slopPx ||
      Math.abs(at.cy - from.startY) > slopPx;

    // window-level move handler used during drag/pan so events keep firing
    // even when the cursor leaves the canvas element.
    const onWindowMouseMove = (e: MouseEvent) => {
      if (!panRef.current && !dragRef.current) return;
      // The button came up somewhere the mouseup never reached us (outside
      // the browser window, say): the gesture is over.
      if ((e.buttons & 1) === 0) {
        releaseDrag();
        requestRender();
        return;
      }
      const { cx, cy } = getPos(e);
      const from = panRef.current ?? dragRef.current;
      if (from && leftSlop(from, { cx, cy }, CLICK_SLOP_PX)) takeView();

      if (panRef.current) {
        const dx = cx - panRef.current.startX;
        const dy = cy - panRef.current.startY;
        transformRef.current.x = panRef.current.ox + dx;
        transformRef.current.y = panRef.current.oy + dy;
        return;
      }

      if (dragRef.current) {
        const { k, x, y } = transformRef.current;
        const wx = (cx - x) / k;
        const wy = (cy - y) / k;
        dragRef.current.node.x = wx;
        dragRef.current.node.y = wy;
        dragRef.current.node.fx = wx;
        dragRef.current.node.fy = wy;
        simRef.current?.alphaTarget(0.1).restart();
        return;
      }
    };

    const onMouseMove = (e: MouseEvent) => {
      if (panRef.current || dragRef.current) return; // handled by window listener

      const { cx, cy } = getPos(e);
      const hit = hitTest(cx, cy);
      if (hit !== hoveredRef.current) {
        hoveredRef.current = hit;
        canvas.style.cursor = hit ? "pointer" : "grab";
        requestRender();
      }
    };

    const onMouseDown = (e: MouseEvent) => {
      pressView();
      if (e.button !== 0) return;
      const { cx, cy } = getPos(e);
      const hit = hitTest(cx, cy);

      if (hit) {
        dragRef.current = { node: hit, startX: cx, startY: cy };
        canvas.style.cursor = "grabbing";
      } else {
        panRef.current = {
          startX: cx,
          startY: cy,
          ox: transformRef.current.x,
          oy: transformRef.current.y,
        };
        canvas.style.cursor = "grabbing";
      }
      requestRender();
    };

    const onMouseUp = (e: MouseEvent) => {
      const { cx, cy } = getPos(e);

      if (dragRef.current) {
        const movedX = Math.abs(cx - dragRef.current.startX);
        const movedY = Math.abs(cy - dragRef.current.startY);
        const moved = movedX > 4 || movedY > 4;

        if (!moved) {
          const node = dragRef.current.node;
          const key = nodeKey(node);
          if (lastClickKeyRef.current === key) {
            void navigate(notePath(node));
            lastClickKeyRef.current = null;
          } else {
            select(selectedRef.current === node ? null : node);
            lastClickKeyRef.current = key;
            setTimeout(() => {
              if (lastClickKeyRef.current === key) {
                lastClickKeyRef.current = null;
              }
            }, 500);
          }
        }

        releaseDrag();
      } else if (panRef.current) {
        const movedX = Math.abs(cx - panRef.current.startX);
        const movedY = Math.abs(cy - panRef.current.startY);
        if (movedX < 4 && movedY < 4) {
          select(null);
          lastClickKeyRef.current = null;
        }
        releaseDrag();
      }

      canvas.style.cursor = hitTest(cx, cy) ? "pointer" : "grab";
      requestRender();
    };

    const onWheel = (e: WheelEvent) => {
      takeView();
      e.preventDefault();
      const { cx, cy } = getPos(e);
      // Proportional factor on a pixel-equivalent delta: Chromium reports a
      // mouse-wheel notch as ~100-120 pixels, Firefox as 3 lines, a trackpad
      // as small continuous pixel deltas (#337).
      const delta = normalizeWheelDelta(
        e.deltaY,
        e.deltaMode,
        canvas.clientHeight,
      );
      const factor = Math.pow(0.999, delta);
      const baseK = zoomAnimRef.current?.targetK ?? transformRef.current.k;
      const targetK = Math.max(0.1, Math.min(8, baseK * factor));
      zoomAnimRef.current = { targetK, cx, cy };
      requestRender();
    };

    // Leaving the canvas with the button still held is not the end of a drag:
    // the window-level listeners keep it following the cursor until the
    // button comes up. Leaving with no button held is, and releases it.
    const onMouseLeave = (e: MouseEvent) => {
      hoveredRef.current = null;
      if ((e.buttons & 1) === 0) releaseDrag();
      requestRender();
    };

    // Switching away mid-gesture (alt-tab, a system dialog) delivers no
    // mouseup or touchend at all.
    const onWindowBlur = () => {
      releaseDrag();
      pinchRef.current = null;
      requestRender();
    };

    // ── touch helpers ────────────────────────────────────────────────────────

    const getTouchPos = (t: Touch) => {
      const rect = canvas.getBoundingClientRect();
      return { cx: t.clientX - rect.left, cy: t.clientY - rect.top };
    };

    const onTouchStart = (e: TouchEvent) => {
      pressView();
      e.preventDefault();
      requestRender();

      if (e.touches.length === 2) {
        takeView();
        // Begin pinch — end any ongoing pan/drag, releasing a held node.
        releaseDrag();
        zoomAnimRef.current = null;
        const a = getTouchPos(e.touches[0]);
        const b = getTouchPos(e.touches[1]);
        pinchRef.current = {
          dist: Math.hypot(b.cx - a.cx, b.cy - a.cy),
          cx: (a.cx + b.cx) / 2,
          cy: (a.cy + b.cy) / 2,
        };
        return;
      }

      if (e.touches.length === 1) {
        pinchRef.current = null;
        const { cx, cy } = getTouchPos(e.touches[0]);
        const hit = hitTest(cx, cy, TOUCH_HIT_TARGET);
        if (hit) {
          dragRef.current = { node: hit, startX: cx, startY: cy };
        } else {
          panRef.current = {
            startX: cx,
            startY: cy,
            ox: transformRef.current.x,
            oy: transformRef.current.y,
          };
        }
      }
    };

    const onTouchMove = (e: TouchEvent) => {
      e.preventDefault();

      if (e.touches.length === 2 && pinchRef.current) {
        const a = getTouchPos(e.touches[0]);
        const b = getTouchPos(e.touches[1]);
        const newDist = Math.hypot(b.cx - a.cx, b.cy - a.cy);
        const midCx = (a.cx + b.cx) / 2;
        const midCy = (a.cy + b.cy) / 2;
        const factor = newDist / pinchRef.current.dist;
        const t = transformRef.current;
        const newK = Math.max(0.1, Math.min(8, t.k * factor));
        // Also pan with the midpoint so two-finger drag works simultaneously
        const panDx = midCx - pinchRef.current.cx;
        const panDy = midCy - pinchRef.current.cy;
        transformRef.current = {
          k: newK,
          x: midCx - ((pinchRef.current.cx - t.x) / t.k) * newK + panDx,
          y: midCy - ((pinchRef.current.cy - t.y) / t.k) * newK + panDy,
        };
        pinchRef.current = { dist: newDist, cx: midCx, cy: midCy };
        return;
      }

      if (e.touches.length === 1) {
        const { cx, cy } = getTouchPos(e.touches[0]);
        const from = panRef.current ?? dragRef.current;
        if (from && leftSlop(from, { cx, cy }, TAP_SLOP_PX)) takeView();

        if (panRef.current) {
          transformRef.current.x =
            panRef.current.ox + (cx - panRef.current.startX);
          transformRef.current.y =
            panRef.current.oy + (cy - panRef.current.startY);
          return;
        }

        if (dragRef.current) {
          const { k, x, y } = transformRef.current;
          const wx = (cx - x) / k;
          const wy = (cy - y) / k;
          dragRef.current.node.x = wx;
          dragRef.current.node.y = wy;
          dragRef.current.node.fx = wx;
          dragRef.current.node.fy = wy;
          simRef.current?.alphaTarget(0.1).restart();
        }
      }
    };

    const onTouchEnd = (e: TouchEvent) => {
      e.preventDefault();
      requestRender();

      if (e.touches.length >= 1) {
        // One finger lifted while two were down — transition to single-finger pan
        releaseDrag();
        pinchRef.current = null;
        const { cx, cy } = getTouchPos(e.touches[0]);
        panRef.current = {
          startX: cx,
          startY: cy,
          ox: transformRef.current.x,
          oy: transformRef.current.y,
        };
        return;
      }

      // All fingers lifted
      pinchRef.current = null;
      const last = e.changedTouches[0];
      const { cx, cy } = getTouchPos(last);

      if (dragRef.current) {
        const moved = leftSlop(dragRef.current, { cx, cy }, TAP_SLOP_PX);

        // A tap selects a note and a tap on the selected note opens it, with
        // no time window (#337): a double-tap had to land twice on a ~5px
        // target inside 500ms. The "Open note" bar offers the same step.
        if (!moved) {
          const node = dragRef.current.node;
          if (selectedRef.current === node) {
            void navigate(notePath(node));
          } else {
            select(node);
          }
        }

        releaseDrag();
      } else if (panRef.current) {
        const moved = leftSlop(panRef.current, { cx, cy }, TAP_SLOP_PX);
        if (!moved) {
          select(null);
          lastClickKeyRef.current = null;
        }
        releaseDrag();
      }
    };

    // The system took the touch (iOS home-indicator swipe, an incoming call,
    // Android's notification shade): no touchend follows.
    const onTouchCancel = () => {
      releaseDrag();
      pinchRef.current = null;
      requestRender();
    };

    canvas.addEventListener("mousemove", onMouseMove);
    canvas.addEventListener("mousedown", onMouseDown);
    window.addEventListener("mousemove", onWindowMouseMove);
    window.addEventListener("mouseup", onMouseUp);
    canvas.addEventListener("wheel", onWheel, { passive: false });
    canvas.addEventListener("mouseleave", onMouseLeave);
    canvas.addEventListener("touchstart", onTouchStart, { passive: false });
    canvas.addEventListener("touchmove", onTouchMove, { passive: false });
    canvas.addEventListener("touchend", onTouchEnd, { passive: false });
    canvas.addEventListener("touchcancel", onTouchCancel);
    window.addEventListener("blur", onWindowBlur);

    return () => {
      canvas.removeEventListener("mousemove", onMouseMove);
      canvas.removeEventListener("mousedown", onMouseDown);
      window.removeEventListener("mousemove", onWindowMouseMove);
      window.removeEventListener("mouseup", onMouseUp);
      canvas.removeEventListener("wheel", onWheel);
      canvas.removeEventListener("mouseleave", onMouseLeave);
      canvas.removeEventListener("touchstart", onTouchStart);
      canvas.removeEventListener("touchmove", onTouchMove);
      canvas.removeEventListener("touchend", onTouchEnd);
      canvas.removeEventListener("touchcancel", onTouchCancel);
      window.removeEventListener("blur", onWindowBlur);
      // Unmounting mid-gesture is an exit path too.
      releaseDrag();
    };
  }, [hitTest, navigate, requestRender, select]);

  // ── keyboard ─────────────────────────────────────────────────────────────────

  // The canvas takes focus, and the arrow keys step the selection through the
  // notes in title order, so the "Open note" bar is reachable without a
  // pointer (#648). A note the step lands on outside the view, or under the
  // "Open note" bar, is brought to its centre at the current zoom. A key held
  // with Alt, Ctrl or Cmd is the browser's (Alt+Left is Back), so it passes.
  const onCanvasKeyDown = useCallback(
    (event: React.KeyboardEvent<HTMLCanvasElement>) => {
      if (event.altKey || event.ctrlKey || event.metaKey) return;
      const current = selectedRef.current;
      if (event.key === "Enter") {
        if (!current) return;
        event.preventDefault();
        void navigate(notePath(current));
        return;
      }
      if (event.key === "Escape") {
        if (!current) return;
        event.preventDefault();
        select(null);
        requestRender();
        return;
      }
      const step = KEY_STEPS[event.key];
      if (step === undefined) return;
      const nodes = [...simNodesRef.current].sort(compareNodesForKeyboard);
      if (nodes.length === 0) return;
      event.preventDefault();
      const at = current ? nodes.indexOf(current) : -1;
      let next: number;
      if (step === "first") next = 0;
      else if (step === "last") next = nodes.length - 1;
      else if (at < 0) next = step > 0 ? 0 : nodes.length - 1;
      else next = (at + step + nodes.length) % nodes.length;
      const node = nodes[next];
      select(node);

      const canvas = canvasRef.current;
      if (canvas) {
        const t = transformRef.current;
        const w = canvas.clientWidth;
        const h = canvas.clientHeight;
        const sx = node.x * t.k + t.x;
        const sy = node.y * t.k + t.y;
        const inView =
          sx >= KEY_VIEW_EDGE_PX &&
          sy >= KEY_VIEW_EDGE_PX &&
          sx <= w - KEY_VIEW_EDGE_PX &&
          sy <= h - KEY_VIEW_BOTTOM_PX;
        if (w > 0 && h > 0 && !inView) {
          pendingFitRef.current = false;
          viewTouchedRef.current = true;
          zoomAnimRef.current = null;
          transformRef.current = {
            k: t.k,
            x: w / 2 - node.x * t.k,
            y: h / 2 - node.y * t.k,
          };
        }
      }
      requestRender();
    },
    [navigate, requestRender, select],
  );

  // ── tag filter toggle ────────────────────────────────────────────────────────

  const [filterOpen, setFilterOpen] = useState(false);
  // Escape closes the tag filter, as it closes every other panel (#844).
  useEffect(() => {
    if (!filterOpen) {
      return;
    }
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key === "Escape") {
        setFilterOpen(false);
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [filterOpen]);

  const toggleTag = useCallback((tag: string) => {
    setActiveTags((prev) => {
      const next = new Set(prev);
      if (next.has(tag)) next.delete(tag);
      else next.add(tag);
      return next;
    });
  }, []);

  // ── render ───────────────────────────────────────────────────────────────────

  // NOTE: canvas is always in the DOM so that refs are valid on mount and
  // effects (resize observer, event listeners) attach correctly.  Loading and
  // error states are rendered as absolutely-positioned overlays instead.

  const tagChips = allTags.length > 0 && (
    <div className="graph-tag-filter">
      {allTags.map((tag) => {
        const hue = tagHue(tag);
        const active = activeTags.has(tag);
        return (
          <button
            key={tag}
            className={`graph-tag-chip${active ? " active" : ""}`}
            style={
              active
                ? ({ "--chip-hue": String(hue) } as React.CSSProperties)
                : undefined
            }
            onClick={() => toggleTag(tag)}
          >
            {active && (
              <span
                className="graph-tag-dot"
                style={{ background: `hsl(${hue}, 60%, 58%)` }}
              />
            )}
            {tag}
          </button>
        );
      })}
    </div>
  );

  const effectiveLoading = loading || loadingVaults;
  const emptyGraph =
    !effectiveLoading &&
    !error &&
    vaultGraphs !== null &&
    vaultGraphs.every((vg) => vg.nodes.length === 0)
      ? describeEmptyGraph(scope, vaultGraphs, participants, vaults)
      : null;

  return (
    <div className="graph-page">
      <div className="graph-header">
        <p className="graph-eyebrow">
          {islandMode
            ? "ALL VAULTS · KNOWLEDGE GRAPH"
            : "Vault · Knowledge Graph"}
        </p>

        <div className="graph-header-row">
          <h1 className="graph-title">Graph</h1>
          {/* A graph that could not be read has no counts, not zero (#845). */}
          {error && !vaultGraphs ? null : (
            <div className="graph-meta-strip">
              <span className="graph-meta-item">
                <span className="graph-meta-num">{nodeCount}</span>
                <span className="graph-meta-lbl">nodes</span>
              </span>
              <span className="graph-meta-sep" />
              <span className="graph-meta-item">
                <span className="graph-meta-num">{edgeCount}</span>
                <span className="graph-meta-lbl">edges</span>
              </span>
            </div>
          )}

          {allTags.length > 0 && (
            <button
              className={`graph-filter-toggle${activeTags.size > 0 ? " has-active" : ""}${filterOpen ? " is-open" : ""}`}
              onClick={() => setFilterOpen((o) => !o)}
              aria-expanded={filterOpen}
            >
              <span className="graph-filter-toggle-label">
                Tags
                {activeTags.size > 0 && (
                  <span className="graph-filter-badge">{activeTags.size}</span>
                )}
              </span>
              <span className="graph-filter-caret" aria-hidden>
                ▾
              </span>
            </button>
          )}
        </div>

        {/* Folded behind the Tags toggle at every width (#530): on desktop an
            inline block under the header, on the phone the overlay below. A
            row of fifty chips was 100px of header before the canvas. */}
        {filterOpen ? (
          <div className="graph-tags-desktop">{tagChips}</div>
        ) : null}

        <p className="graph-hint">
          Scroll to zoom · Drag background to pan · Click node to select ·
          Double-click to open · Arrow keys step through notes
        </p>

        {islandMode && notDrawnVaultNames.length > 0 && (
          <p className="graph-not-drawn">
            {describeVaultsNotDrawn(notDrawnVaultNames)}
          </p>
        )}
      </div>

      {/* Mobile-only filter overlay — sits on top of canvas, doesn't push it */}
      {filterOpen && (
        <button
          className="graph-filter-backdrop"
          aria-label="Close filter"
          onClick={() => setFilterOpen(false)}
        />
      )}
      <div className="graph-tags-mobile" aria-hidden={!filterOpen}>
        {tagChips}
      </div>

      <div className="graph-canvas-wrap" ref={wrapRef}>
        <canvas
          ref={canvasRef}
          className="graph-canvas"
          role="application"
          aria-label="Note graph"
          aria-describedby="graph-keyboard-hint"
          tabIndex={0}
          onKeyDown={onCanvasKeyDown}
        />
        <p id="graph-keyboard-hint" className="visually-hidden">
          Arrow keys step through the notes by title. Enter opens the selected
          note, Escape clears the selection.
        </p>
        <p className="visually-hidden" role="status">
          {selectedNote ? `Selected: ${selectedNote.title}` : ""}
        </p>

        {selectedNote && (
          <div className="graph-selection">
            <span className="graph-selection-title">{selectedNote.title}</span>
            <UiButton
              type="button"
              className="graph-selection-open"
              onClick={() => void navigate(notePath(selectedNote.node))}
            >
              Open note
            </UiButton>
          </div>
        )}

        {effectiveLoading && (
          <div className="graph-overlay">
            <div className="graph-loading-pulse" />
            <div className="graph-loading-label">Mapping your vault…</div>
          </div>
        )}

        {!effectiveLoading && (error || !vaultGraphs) && (
          <div className="graph-overlay">
            <StateBlock
              tone="error"
              title="Graph Unavailable"
              description={error?.message ?? "Could not load graph data."}
              actionLabel={error?.retryable === false ? undefined : "Try again"}
              onAction={tryAgain}
            />
          </div>
        )}

        {emptyGraph && (
          <div className="graph-overlay">
            <StateBlock
              title={emptyGraph.title}
              description={emptyGraph.description}
            />
          </div>
        )}
      </div>
    </div>
  );
}
