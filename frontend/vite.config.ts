import { createHash } from "node:crypto";
import { readFileSync } from "node:fs";
import { defineConfig } from "vitest/config";
import react from "@vitejs/plugin-react";
import type { Plugin, Rolldown } from "vite";
import { VitePWA } from "vite-plugin-pwa";

// Packages the app loads only through a dynamic `import()`, for a note that
// needs them: Mermaid for a diagram fence, PDF.js for an embedded PDF.
const LAZY_PACKAGES = ["/node_modules/mermaid/", "/node_modules/pdfjs-dist/"];

/** The part of an emitted chunk `findLazyChunks` reads. */
export type ChunkGraphNode = {
  fileName: string;
  imports: string[];
  dynamicImports: string[];
  isEntry: boolean;
  isDynamicEntry: boolean;
  facadeModuleId: string | null;
};

/**
 * Every chunk those imports pull in that the app shell does not already load:
 * Mermaid alone is some ninety diagram, parser and layout chunks. The
 * install-time precache is all-or-nothing, so each one in it is one more
 * request that can fail the whole install, for code most notes never run
 * (#332). Found from the bundle graph rather than by file name, because
 * Mermaid's chunk names change with every release.
 */
export function findLazyChunks(chunks: Iterable<ChunkGraphNode>): Set<string> {
  const byName = new Map<string, ChunkGraphNode>();
  for (const chunk of chunks) {
    byName.set(chunk.fileName, chunk);
  }
  const reach = (
    roots: string[],
    next: (chunk: ChunkGraphNode) => string[],
    stopAt: ReadonlySet<string> = new Set(),
  ) => {
    const seen = new Set<string>();
    const stack = [...roots];
    while (stack.length > 0) {
      const fileName = stack.pop()!;
      const chunk = byName.get(fileName);
      if (!chunk || seen.has(fileName) || stopAt.has(fileName)) {
        continue;
      }
      seen.add(fileName);
      stack.push(...next(chunk));
    }
    return seen;
  };
  const all = [...byName.values()];
  const eager = reach(
    all.filter((chunk) => chunk.isEntry).map((chunk) => chunk.fileName),
    (chunk) => chunk.imports,
  );
  return reach(
    all
      .filter(
        (chunk) =>
          chunk.isDynamicEntry &&
          LAZY_PACKAGES.some((dir) => chunk.facadeModuleId?.includes(dir)),
      )
      .map((chunk) => chunk.fileName),
    (chunk) => [...chunk.imports, ...chunk.dynamicImports],
    // A Mermaid chunk can import a shared helper from the app shell; the walk
    // must not continue from there into the shell's own lazy imports.
    eager,
  );
}

// Filled at `generateBundle`, read when the worker is generated afterwards.
let lazyChunks = new Set<string>();

function trackLazyChunks(): Plugin {
  return {
    name: "hatchdoor:track-lazy-chunks",
    apply: "build",
    generateBundle(_options, bundle) {
      lazyChunks = findLazyChunks(
        Object.values(bundle).filter(
          (file): file is Rolldown.OutputChunk => file.type === "chunk",
        ),
      );
    },
  };
}

/** The page background of each theme, `--bg` in base.css. */
export type ThemeBackgrounds = { light: string; dark: string };

/**
 * `--bg` from the light and the dark token blocks of base.css, read the way
 * `docs/design/palette.py` finds them. The browser bar colour and the
 * installed app's splash are filled from these at build time, so a palette
 * change reaches them (#648). A block without the token fails the build
 * rather than shipping a stale colour.
 */
export function readThemeBackgrounds(css: string): ThemeBackgrounds {
  const read = (name: keyof ThemeBackgrounds) => {
    const marker = `:root[data-theme="${name}"]`;
    const start = css.indexOf(marker);
    const end = start < 0 ? -1 : css.indexOf("}", start);
    const block = end < 0 ? "" : css.slice(start + marker.length, end);
    const value = /--bg:\s*([^;]+);/.exec(block)?.[1].trim();
    if (!value) {
      throw new Error(`base.css: no --bg in the ${name} token block`);
    }
    return value;
  };
  return { light: read("light"), dark: read("dark") };
}

/** index.html with its `%THEME_BG_LIGHT%` and `%THEME_BG_DARK%` placeholders
 * filled. A missing placeholder is an error: the page would ship a colour no
 * build step owns. */
export function fillThemeColors(html: string, bg: ThemeBackgrounds): string {
  let out = html;
  for (const [placeholder, value] of [
    ["%THEME_BG_LIGHT%", bg.light],
    ["%THEME_BG_DARK%", bg.dark],
  ] as const) {
    if (!out.includes(placeholder)) {
      throw new Error(`index.html: no ${placeholder} placeholder`);
    }
    out = out.replaceAll(placeholder, value);
  }
  return out;
}

const THEME_BG = readThemeBackgrounds(
  readFileSync(`${import.meta.dirname}/src/styles/base.css`, "utf8"),
);

function themeColorsFromTokens(): Plugin {
  return {
    name: "hatchdoor:theme-colors-from-tokens",
    transformIndexHtml: (html) => fillThemeColors(html, THEME_BG),
  };
}

// Navigations the service worker leaves to the network instead of answering
// with the precached app shell. Workbox tests each against the address's path
// and query.
//
// The path prefixes keep the fallback from swallowing server routes. On iOS
// standalone PWAs the `download` attribute is ignored and the anchor click
// becomes a navigation; without them the service worker serves the cached
// index.html, so a `.md` download arrives as an HTML file. They mirror
// `SPA_RESERVED_PREFIXES` in src/handlers/spa.rs, which a test there checks.
//
// The query pattern is the sign-in marker (`SIGN_IN_MARKER` in
// src/api/proxySignIn.ts): an address carrying it is a trip to the sign-in
// proxy in front of Hatchdoor, which only the network can make (#812).
export const NAVIGATION_DENYLIST = [
  /^\/api\//,
  /^\/vault-assets\//,
  /^\/health/,
  /^\/docs\//,
  /^\/llms\.txt/,
  /^\/cdn-cgi\//,
  /[?&]hatchdoor-sign-in=/,
];

// The script the worker loads ahead of Workbox to follow a sign-in trip
// (#814). The worker's own file is always revalidated, but a script it imports
// may come from the browser's HTTP cache, so its address changes with it.
export const SIGN_IN_TRIP_SCRIPT = `sign-in-trip.js?v=${createHash("sha256")
  .update(readFileSync(`${import.meta.dirname}/public/sign-in-trip.js`))
  .digest("hex")
  .slice(0, 12)}`;

// The backend `npm run dev` asks: the one a plain `cargo run` starts, unless
// `just dev-start` names the port of its own.
const DEV_BACKEND = `http://127.0.0.1:${process.env.HATCHDOOR_DEV_BACKEND_PORT || "42824"}`;

export default defineConfig({
  plugins: [
    react(),
    trackLazyChunks(),
    themeColorsFromTokens(),
    VitePWA({
      registerType: "autoUpdate",
      manifest: {
        name: "Hatchdoor",
        short_name: "Hatchdoor",
        description: "Self-hosted Markdown vault web app",
        start_url: "/",
        display: "standalone",
        // Android Chrome paints the installed app's splash screen and its
        // task-switcher card from these, and the manifest has no light/dark
        // form (index.html carries both for the in-browser bar). Dark is the
        // milder mismatch: a brief dark splash before a light UI, instead of
        // a cream flash on every cold start in dark mode (#332).
        background_color: THEME_BG.dark,
        theme_color: THEME_BG.dark,
        icons: [
          {
            src: "/android-chrome-192x192.png",
            sizes: "192x192",
            type: "image/png",
          },
          {
            src: "/android-chrome-512x512.png",
            sizes: "512x512",
            type: "image/png",
          },
          {
            src: "/android-chrome-512x512.png",
            sizes: "512x512",
            type: "image/png",
            purpose: "maskable",
          },
        ],
      },
      workbox: {
        globPatterns: ["**/*.{js,css,html,svg,png,ico,woff2}"],
        // PDF.js is loaded only for an embedded PDF. Keeping its renderer and
        // worker out of the install-time precache preserves that lazy boundary.
        // The link preview picture is fetched by chat apps, never by the app
        // itself, so no visitor's browser should download it at install.
        // The sign-in script is the worker's own, kept by the browser with it.
        globIgnores: [
          "**/pdf-*.js",
          "**/pdf.worker*.mjs",
          "link-preview.png",
          "sign-in-trip.js",
        ],
        // The same boundary for everything else those two imports pull in,
        // above all Mermaid's diagram tree (see `trackLazyChunks`).
        manifestTransforms: [
          (entries) => ({
            manifest: entries.filter((entry) => !lazyChunks.has(entry.url)),
            warnings: [],
          }),
        ],
        // Out of the precache, those chunks are fetched the first time a note
        // needs them and kept from then on, so a Mermaid note that rendered
        // once still renders offline. Their names carry a content hash, so a
        // cached copy is never stale.
        runtimeCaching: [
          {
            urlPattern: ({ sameOrigin, url }) =>
              sameOrigin &&
              url.pathname.startsWith("/assets/") &&
              /\.m?js$/.test(url.pathname),
            handler: "CacheFirst",
            options: {
              cacheName: "hatchdoor-lazy-chunks",
              expiration: {
                maxEntries: 300,
                maxAgeSeconds: 60 * 60 * 24 * 30,
                purgeOnQuotaError: true,
              },
            },
          },
        ],
        importScripts: [SIGN_IN_TRIP_SCRIPT],
        navigateFallbackDenylist: NAVIGATION_DENYLIST,
      },
    }),
  ],
  server: {
    port: 5173,
    proxy: Object.fromEntries(
      ["/api", "/health", "/vault-assets", "/docs/", "/llms.txt"].map(
        // The backend compares the address a request came from with the one it
        // was sent to (ADR-58), so it has to see the frontend's.
        (path) => [path, { target: DEV_BACKEND, changeOrigin: false }],
      ),
    ),
  },
  test: {
    environment: "jsdom",
    setupFiles: "./src/test/setup.ts",
    // The live editor's library ships extensionless ESM imports, which Node's
    // resolver refuses; served through Vite's instead, as the browser gets it.
    server: { deps: { inline: ["@atomic-editor/editor"] } },
    // One jsdom per worker instead of one per file: about 20 s instead of 80 s
    // on 4 cores. The setup file resets what files would otherwise leak.
    isolate: false,
    css: true,
    testTimeout: 15_000,
    coverage: {
      provider: "v8",
      reporter: ["text", "json-summary", "html"],
      include: ["src/**/*.{ts,tsx}"],
      exclude: ["src/**/*.test.{ts,tsx}", "src/test/**", "src/main.tsx"],
      thresholds: {
        lines: 70,
        functions: 70,
        statements: 70,
        branches: 60,
      },
    },
  },
  build: {
    rollupOptions: {
      output: {
        manualChunks(id) {
          if (!id.includes("node_modules")) {
            return;
          }

          if (
            id.includes("/react/") ||
            id.includes("/react-dom/") ||
            id.includes("/react-router")
          ) {
            return "react-vendor";
          }

          if (
            id.includes("/react-markdown/") ||
            id.includes("/remark-") ||
            id.includes("/rehype-") ||
            id.includes("/micromark") ||
            id.includes("/mdast-") ||
            id.includes("/hast-") ||
            id.includes("/unified/") ||
            id.includes("/unist-") ||
            id.includes("/vfile")
          ) {
            return "markdown-vendor";
          }

          if (id.includes("/katex/")) {
            return "katex-vendor";
          }
        },
      },
    },
  },
});
