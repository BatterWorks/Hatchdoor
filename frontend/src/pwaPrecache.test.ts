import { describe, expect, it } from "vitest";

import {
  findLazyChunks,
  NAVIGATION_DENYLIST,
  type ChunkGraphNode,
} from "../vite.config.ts";
import { signInAddress } from "./api/proxySignIn";

function chunk(
  fileName: string,
  fields: Partial<ChunkGraphNode> = {},
): ChunkGraphNode {
  return {
    fileName,
    imports: [],
    dynamicImports: [],
    isEntry: false,
    isDynamicEntry: false,
    facadeModuleId: null,
    ...fields,
  };
}

// The install-time precache is all-or-nothing, and Mermaid's diagram tree is
// most of what used to be in it (#332).
describe("service-worker precache boundary", () => {
  const bundle = [
    chunk("assets/index.js", {
      isEntry: true,
      imports: ["assets/react-vendor.js"],
      dynamicImports: [
        "assets/mermaid.core.js",
        "assets/pdf.js",
        "assets/workbox-window.js",
      ],
    }),
    chunk("assets/react-vendor.js"),
    chunk("assets/workbox-window.js", {
      isDynamicEntry: true,
      facadeModuleId: "/app/node_modules/workbox-window/build/index.mjs",
    }),
    chunk("assets/mermaid.core.js", {
      isDynamicEntry: true,
      facadeModuleId: "/app/node_modules/mermaid/dist/mermaid.core.mjs",
      // Shared helpers the shell also loads stay precached, and the walk does
      // not follow the shell's own dynamic imports from there.
      imports: ["assets/index.js", "assets/chunk-ABC.js"],
      dynamicImports: ["assets/flowDiagram.js"],
    }),
    chunk("assets/chunk-ABC.js"),
    chunk("assets/flowDiagram.js", {
      isDynamicEntry: true,
      facadeModuleId: "/app/node_modules/mermaid/dist/flowDiagram.mjs",
      imports: ["assets/cytoscape.esm.js", "assets/react-vendor.js"],
    }),
    chunk("assets/cytoscape.esm.js"),
    chunk("assets/pdf.js", {
      isDynamicEntry: true,
      facadeModuleId: "/app/node_modules/pdfjs-dist/build/pdf.mjs",
    }),
  ];

  it("leaves out everything only Mermaid or PDF.js reaches", () => {
    expect([...findLazyChunks(bundle)].sort()).toEqual([
      "assets/chunk-ABC.js",
      "assets/cytoscape.esm.js",
      "assets/flowDiagram.js",
      "assets/mermaid.core.js",
      "assets/pdf.js",
    ]);
  });

  it("keeps the app shell and its own lazy imports precached", () => {
    const lazy = findLazyChunks(bundle);
    expect(lazy.has("assets/index.js")).toBe(false);
    expect(lazy.has("assets/react-vendor.js")).toBe(false);
    expect(lazy.has("assets/workbox-window.js")).toBe(false);
  });
});

describe("service-worker precache wiring", () => {
  it("filters the precache by that boundary and caches those chunks on first use", async () => {
    const { default: viteConfig } = await import("../vite.config.ts?raw");
    expect(viteConfig).toMatch(
      /manifestTransforms:[\s\S]*!lazyChunks\.has\(entry\.url\)/,
    );
    expect(viteConfig).toMatch(
      /cacheName:\s*"hatchdoor-lazy-chunks"[\s\S]*handler|handler:\s*"CacheFirst"[\s\S]*cacheName:\s*"hatchdoor-lazy-chunks"/,
    );
  });
});

// Workbox tests a navigation's path and query against the denylist; a match
// goes to the network instead of the precached shell.
function reachesNetwork(href: string): boolean {
  const url = new URL(href);
  return NAVIGATION_DENYLIST.some((pattern) =>
    pattern.test(url.pathname + url.search),
  );
}

describe("service-worker navigations", () => {
  it("hands the generated worker this denylist", async () => {
    const { default: viteConfig } = await import("../vite.config.ts?raw");
    expect(viteConfig).toMatch(
      /navigateFallbackDenylist:\s*NAVIGATION_DENYLIST,/,
    );
  });

  it("lets the navigation meant for a sign-in proxy reach the network (#812)", () => {
    expect(
      reachesNetwork(signInAddress("https://notes.example/v/main/n/garden")),
    ).toBe(true);
    expect(
      reachesNetwork(signInAddress("https://notes.example/?view=read")),
    ).toBe(true);
  });

  it("answers an ordinary navigation from the installed shell", () => {
    for (const href of [
      "https://notes.example/",
      "https://notes.example/v/main/n/garden?view=read",
      "https://notes.example/v/main/n/hatchdoor-sign-in",
      "https://notes.example/?not-hatchdoor-sign-in=1",
    ]) {
      expect(reachesNetwork(href), href).toBe(false);
    }
  });
});
