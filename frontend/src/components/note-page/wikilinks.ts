import {
  createContext,
  useEffect,
  useState,
  useSyncExternalStore,
} from "react";

import {
  escapeMarkdownLabel,
  ownNoteFragment,
  parseWikilinkTarget,
} from "../../lib/markdown";
import { blockAnchorId, fragmentAnchor } from "../../lib/noteHeadings";
import { apiFetch, withAccessToken } from "../../api/api";
import type { VaultId, VaultResolveBatchResponse } from "../../types";
import {
  decodePercent,
  findMarkdownFilePaths,
  findMarkdownNoteLinks,
  markdownFileReadings,
  noteLinkTarget,
} from "./markdownLinks";
import { fitsWikilink } from "./linkStyle";
import { missingNoteHref, type NoteLinkRef } from "./missingLinks";
import { noteEmbedHref } from "./noteEmbeds";
import { readNoteSpans, WIKILINK_PATTERN, type NoteSpans } from "./noteTree";

export type ResolvedWikilink = { slug: string; archived: boolean };

// Resolution results are stable for the life of the page, and every content
// change re-runs this effect, so without a cache each keystroke-driven commit
// re-POSTs every target in the note and widens the settling window. Keyed by
// Vault, linking note and target: wikilinks are always resolved within their
// own Vault (cross-Vault resolution is ruled out by #62), and between two
// namesakes the one nearest the linking note wins (#626), so the same target
// can name different notes from different notes.
const resolveCache = new Map<string, ResolvedWikilink | null>();

// Assets resolve relative to the note that embeds them, so the same target in
// two notes at different depths can legitimately be two different files. The
// note's path is part of the key for exactly that reason.
const assetResolveCache = new Map<string, string | null>();

// Markdown note links (ADR-28) name a note by path from the linking note's
// folder, so like assets they are keyed by the note's path as well.
const noteLinkResolveCache = new Map<string, ResolvedWikilink | null>();

// The most targets of all kinds the server takes in one request
// (`MAX_RESOLVE_BATCH` in `src/handlers/api.rs`); it refuses a longer one whole.
const MAX_RESOLVE_BATCH = 200;

/** The Vault file each path in a note names, `null` when the server found
 * none. A Markdown path is kept decoded. */
export type ResolvedAssets = ReadonlyMap<string, string | null>;

const NO_ASSETS: ResolvedAssets = new Map();

/** The answers for the note being drawn, which its Markdown pictures and PDF
 * links read ({@link markdownAssetHref}). */
export const ResolvedAssetsContext = createContext(NO_ASSETS);

/**
 * Forget what this Vault's links and embeds resolved to. A delete and its Undo
 * change the answer of every link to that note while the page lives on, so the
 * app calls this after both (#848), and after a new note (#851). So does a
 * rename, a move or an archive: a name alone, `![[photo.png]]`, stays as
 * written when its file goes elsewhere (#874). The note on screen asks again at
 * once, any other when it is next drawn.
 */
export function forgetResolvedTargets(vaultId: VaultId): void {
  const caches: Map<string, unknown>[] = [
    resolveCache,
    assetResolveCache,
    noteLinkResolveCache,
  ];
  for (const cache of caches) {
    for (const key of [...cache.keys()]) {
      if (key.startsWith(`${vaultId}:`)) {
        cache.delete(key);
      }
    }
  }
  timesForgotten += 1;
  for (const askAgain of forgetListeners) {
    askAgain();
  }
}

let timesForgotten = 0;
const forgetListeners = new Set<() => void>();

function onForgotten(askAgain: () => void): () => void {
  forgetListeners.add(askAgain);
  return () => forgetListeners.delete(askAgain);
}

// Every target is read from the note it is written in: assets and Markdown
// note links by path, wikilinks to break a tie between namesakes.
function pathCacheKey(
  vaultId: VaultId,
  noteRelativePath: string,
  target: string,
): string {
  return `${vaultId}:${noteRelativePath}:${target}`;
}

// The answers `cache` already holds for `targets`, and the targets it lacks.
function fromCache<T>(
  cache: Map<string, T | null>,
  targets: string[],
  keyOf: (target: string) => string,
): { found: Map<string, T | null>; missing: string[] } {
  const found = new Map<string, T | null>();
  const missing: string[] = [];
  for (const target of targets) {
    const key = keyOf(target);
    if (cache.has(key)) {
      found.set(target, cache.get(key) ?? null);
    } else {
      missing.push(target);
    }
  }
  return { found, missing };
}

// The href a resolved note link gets, wikilink or Markdown link alike, and
// the one a missing one gets. `anchor` is already a heading slug.
function noteRouteHref(
  vaultId: VaultId,
  hit: ResolvedWikilink,
  anchor: string,
): string {
  const prefix = hit.archived
    ? "/__archived__/"
    : `/v/${encodeURIComponent(vaultId)}/n/`;
  return `${prefix}${hit.slug}${anchor ? `#${anchor}` : ""}`;
}

/**
 * The wikilink targets as the server is asked for them, and the way back from
 * each answer to the targets as written. A link that names only a place in its
 * own note, `[[#Heading]]` or `[[#^id]]`, has no note name to look up (#727):
 * it is asked as that note's own path from the Vault root, which no other note
 * answers to. No wikilink can hold some paths, `C# tips` among them, so such a
 * note is asked for once as a Markdown note link, `own.link`, whose answer is
 * that of every target in `own.parts` (#982).
 */
function serverTargets(
  targets: string[],
  noteRelativePath: string,
): {
  sent: string[];
  writtenAs: (answered: string) => string[];
  own: { link: string; parts: string[] } | null;
} {
  const ownPath = noteRelativePath.replace(/\\/g, "/");
  const written = new Map<string, string[]>();
  const ownParts: string[] = [];
  for (const target of targets) {
    const isOwn = ownPath !== "" && ownNoteFragment(target) !== null;
    if (isOwn && !fitsWikilink(ownPath)) {
      ownParts.push(target);
      continue;
    }
    const sent = isOwn ? `/${ownPath}${target}` : target;
    written.set(sent, [...(written.get(sent) ?? []), target]);
  }
  return {
    sent: [...written.keys()],
    writtenAs: (answered) => written.get(answered) ?? [answered],
    own:
      ownParts.length > 0
        ? { link: rootNoteLink(ownPath), parts: ownParts }
        : null,
  };
}

/** The Markdown note link from the Vault root to the note at `relativePath`,
 * which has no extension: `README.md` there is the file `README.md.md`. */
function rootNoteLink(relativePath: string): string {
  return `/${relativePath.split("/").map(encodeURIComponent).join("/")}.md`;
}

/**
 * Rewrite every wikilink in `markdown` to a markdown link or image, and every
 * Markdown note link to the same in-app route a wikilink gets. What the page
 * shows as written, such as code, stays as it is.
 *
 * A file is named by its path, never by the address that serves it: that one
 * holds the web token, and whatever surrounds a link can turn it into text
 * (#970). {@link markdownAssetHref} finds the address once the Markdown is
 * parsed.
 *
 * Line-count preserving by contract: the result always has exactly as many
 * lines as the input, which is what lets a rendered node's position be mapped
 * back to a line in the file.
 */
export function rewriteWikilinks(
  vaultId: VaultId,
  markdown: string,
  resolved: Map<string, ResolvedWikilink | null>,
  resolvedAssets: ResolvedAssets = NO_ASSETS,
  resolvedNoteLinks: Map<string, ResolvedWikilink | null> = new Map(),
): string {
  const spans = readNoteSpans(markdown);
  const edits = markdownDestinationEdits(
    vaultId,
    markdown,
    spans,
    resolvedNoteLinks,
  );
  let lastWikilinkEnd = 0;
  for (const match of markdown.matchAll(WIKILINK_PATTERN)) {
    const [whole, bang, body] = match;
    const written = spans.shownAsWritten(match.index);
    // Right behind a bracket the link would read as a reference in a note that
    // defines a label (#997), so a character that takes no room parts the two.
    const parted =
      spans.hasDefinition &&
      markdown[match.index - 1] === "]" &&
      lastWikilinkEnd !== match.index;
    lastWikilinkEnd = match.index + whole.length;
    edits.push({
      start: match.index,
      end: match.index + whole.length,
      text: written
        ? // Read as one word, a link in a cell's code did not end the cell.
          written.cell
          ? whole.replace(/(?<!\\)\|/g, "\\|")
          : whole
        : (parted ? "&NoBreak;" : "") +
          wikilinkMarkdown(
            vaultId,
            bang === "!",
            body,
            resolved,
            resolvedAssets,
          ),
    });
  }
  edits.sort((a, b) => a.start - b.start);
  let out = "";
  let cursor = 0;
  for (const edit of edits) {
    if (edit.start < cursor) {
      continue;
    }
    out += markdown.slice(cursor, edit.start) + edit.text;
    cursor = edit.end;
  }
  return out + markdown.slice(cursor);
}

type TextEdit = { start: number; end: number; text: string };

/** The Markdown link or image that stands in for one wikilink. */
function wikilinkMarkdown(
  vaultId: VaultId,
  embed: boolean,
  body: string,
  resolved: Map<string, ResolvedWikilink | null>,
  resolvedAssets: ResolvedAssets,
): string {
  const parsed = parseWikilinkTarget(body);
  const isCanvas = isCanvasAssetTarget(parsed.target);
  if (embed) {
    // A note embed draws the note's content (#699); the renderer gets it
    // as an `/__embed__/` link and falls back to the note link (#573) when
    // it cannot. A name that reads as a note is tried as one first; any
    // other name only when no file answered to it, so `![[Release 2.8]]`
    // still finds its note.
    const [pathPart] = splitPathSuffix(parsed.target);
    const noteName = isNoteEmbedTarget(pathPart);
    const filePath = resolvedAssets.get(pathPart);
    if (noteName || !filePath) {
      // A note embedding a part of itself is left to #699's rules, which
      // name no such form: it draws as it did before #727.
      const hit =
        ownNoteFragment(parsed.target) === null
          ? (resolved.get(parsed.target) ?? null)
          : null;
      if (hit) {
        const href = noteEmbedHref({
          slug: hit.slug,
          archived: hit.archived,
          anchor: wikilinkAnchor(parsed.target),
        });
        const label = wikilinkDisplayLabel(body, parsed.label, hit.archived);
        return `[${escapeMarkdownLabel(label)}](${href})`;
      }
      if (noteName && !filePath) {
        return `[${escapeMarkdownLabel(parsed.label)}](${missingNoteHref({ form: "wikilink", target: parsed.target })})`;
      }
    }
    // Hatchdoor does not draw a canvas (ADR-53): its embed is a link that
    // downloads the file, never an image that cannot load.
    return `${isCanvas ? "" : "!"}[${escapeMarkdownLabel(parsed.label)}](${fileDestination(parsed.target)})`;
  }

  if (isPdfAssetTarget(parsed.target) || isCanvas) {
    return `[${escapeMarkdownLabel(parsed.label)}](${fileDestination(parsed.target)})`;
  }

  const hit = resolved.get(parsed.target) ?? null;
  if (hit) {
    const href = noteRouteHref(vaultId, hit, wikilinkAnchor(parsed.target));
    const label =
      ownNoteFragment(parsed.target) === null
        ? wikilinkDisplayLabel(body, parsed.label, hit.archived)
        : parsed.label;
    return `[${escapeMarkdownLabel(label)}](${href})`;
  }
  return `[${escapeMarkdownLabel(parsed.label)}](${missingNoteHref({ form: "wikilink", target: parsed.target })})`;
}

/** A wikilink's file target as a Markdown destination, which the parser hands
 * to the renderer as the same path and suffix. Nobody reads this text, so more
 * is encoded than `encodeLinkPath` does for a note's file: a backslash and an
 * `&` mean something to the parser too. */
function fileDestination(target: string): string {
  if (/^(https?:|data:|blob:)/i.test(target)) {
    return target;
  }
  const [path, suffix] = splitPathSuffix(target);
  const encoded = path.split("/").map(encodeURIComponent).join("/");
  return (encoded + suffix).replace(
    /[\s()<>\\]/g,
    (char) =>
      `%${char.charCodeAt(0).toString(16).toUpperCase().padStart(2, "0")}`,
  );
}

/**
 * What points each Markdown note link's destination at its note's route, or at
 * the `/__missing__/` form a missing wikilink gets, so the renderer needs no
 * branch of its own for them. Only destinations change: link text and titles
 * stay as written, and so does the line count. A path to a file stays as
 * written too: {@link markdownAssetHref} reads it once it is parsed.
 */
function markdownDestinationEdits(
  vaultId: VaultId,
  markdown: string,
  spans: NoteSpans,
  resolved: Map<string, ResolvedWikilink | null>,
): TextEdit[] {
  return findMarkdownNoteLinks(markdown, spans).map((link) => {
    const hit = resolved.get(link.rawPath) ?? null;
    return {
      start: link.angle ? link.start - 1 : link.start,
      end: link.angle ? link.end + 1 : link.end,
      text: hit
        ? noteRouteHref(vaultId, hit, markdownAnchor(link.anchor))
        : missingNoteHref({
            form: "markdown",
            target: markdown.slice(link.start, link.end),
          }),
    };
  });
}

/**
 * Resolved markdown, plus the input it was resolved from.
 *
 * Resolution awaits a network round-trip, so between a content change and the
 * response the rendered tree describes the *previous* document. Every block
 * range read during that window is stale, and acting on one edits the wrong
 * lines. Callers compare `resolvedFor` against the current input to know when
 * it is safe to address blocks by line.
 */
export function useResolvedWikilinks(
  vaultId: VaultId,
  markdown: string,
  noteRelativePath: string,
): {
  resolved: string;
  resolvedFor: string;
  revision: number;
  /** For {@link ResolvedAssetsContext} around whatever draws `resolved`. */
  assets: ResolvedAssets;
} {
  // Forgetting asks again for a note that stays on screen: going Back at once
  // from a new note never leaves the page that linked to it (#851).
  const revision = useSyncExternalStore(onForgotten, () => timesForgotten);
  const [state, setState] = useState({
    resolved: markdown,
    resolvedFor: markdown,
    revision,
    assets: NO_ASSETS,
  });

  useEffect(() => {
    let cancelled = false;

    if (!markdown) {
      queueMicrotask(() =>
        setState({
          resolved: "",
          resolvedFor: "",
          revision,
          assets: NO_ASSETS,
        }),
      );
      return;
    }

    void (async () => {
      const matches = [...markdown.matchAll(WIKILINK_PATTERN)];
      // A PDF or a canvas is a file whether it is linked or embedded.
      const isFileTarget = (match: RegExpMatchArray) => {
        const target = parseWikilinkTarget(match[2]).target;
        return isPdfAssetTarget(target) || isCanvasAssetTarget(target);
      };
      const isAsset = (match: RegExpMatchArray) =>
        match[1] === "!" || isFileTarget(match);
      // Embeds go out as note targets too, PDFs and canvases aside: one that names no file
      // may name a note, and is then drawn as a link to it (#573).
      const rawTargets = matches
        .filter((m) => !isFileTarget(m))
        .map((m) => parseWikilinkTarget(m[2]).target)
        .filter((target) => target.length > 0);
      const uniqueTargets = [...new Set(rawTargets)];
      // Assets are sent by path part: the server resolves a file, and a
      // `#page=3` suffix addresses the viewer rather than naming a different
      // one.
      const uniqueAssetTargets = [
        ...new Set([
          ...matches
            .filter(isAsset)
            .map((m) => splitPathSuffix(parseWikilinkTarget(m[2]).target)[0])
            .filter((target) => target.length > 0),
          // A Markdown path to a file is read the same way (ADR-28's
          // ladder), so it is resolved by the server too: a root-anchored
          // or bare-name path does not resolve against the note's folder.
          ...findMarkdownFilePaths(markdown),
        ]),
      ];

      const uniqueNoteLinkTargets = [
        ...new Set(findMarkdownNoteLinks(markdown).map((link) => link.rawPath)),
      ];

      const pathKey = (target: string) =>
        pathCacheKey(vaultId, noteRelativePath, target);
      const { found: map, missing } = fromCache(
        resolveCache,
        uniqueTargets,
        pathKey,
      );
      const { found: assetMap, missing: missingAssets } = fromCache(
        assetResolveCache,
        uniqueAssetTargets,
        pathKey,
      );
      const { found: noteLinkMap, missing: missingNoteLinks } = fromCache(
        noteLinkResolveCache,
        uniqueNoteLinkTargets,
        pathKey,
      );

      const asked = serverTargets(missing, noteRelativePath);
      const asks = [
        ...asked.sent.map((target) => ({ kind: "targets", target })),
        ...missingAssets.map((target) => ({ kind: "asset_targets", target })),
        ...[
          ...new Set(
            asked.own === null
              ? missingNoteLinks
              : [...missingNoteLinks, asked.own.link],
          ),
        ].map((target) => ({ kind: "note_link_targets", target })),
      ];
      const ask = async (batch: typeof asks) => {
        const of = (kind: string) =>
          batch.filter((one) => one.kind === kind).map((one) => one.target);
        const noteLinks = of("note_link_targets");
        try {
          const res = await apiFetch(
            `/api/v1/vaults/${encodeURIComponent(vaultId)}/resolve-batch`,
            {
              method: "POST",
              headers: {
                "Content-Type": "application/json",
              },
              body: JSON.stringify({
                targets: of("targets"),
                asset_targets: of("asset_targets"),
                // Sent only when there are some, so a note without Markdown
                // note links asks exactly what it asked before ADR-28.
                ...(noteLinks.length > 0 && { note_link_targets: noteLinks }),
                note_path: noteRelativePath,
              }),
            },
          );

          if (res.ok) {
            const json = (await res.json()) as VaultResolveBatchResponse;
            for (const result of json.results) {
              const resolved = result.slug
                ? { slug: result.slug, archived: result.archived }
                : null;
              for (const target of asked.writtenAs(result.target)) {
                map.set(target, resolved);
                resolveCache.set(pathKey(target), resolved);
              }
            }
            for (const result of json.note_link_results ?? []) {
              const resolved = result.slug
                ? { slug: result.slug, archived: result.archived }
                : null;
              noteLinkMap.set(result.target, resolved);
              noteLinkResolveCache.set(pathKey(result.target), resolved);
              if (asked.own !== null && result.target === asked.own.link) {
                for (const target of asked.own.parts) {
                  map.set(target, resolved);
                  resolveCache.set(pathKey(target), resolved);
                }
              }
            }
            for (const result of json.asset_results ?? []) {
              assetMap.set(result.target, result.path);
              assetResolveCache.set(pathKey(result.target), result.path);
            }
          }
        } catch {
          // Leave unresolved values as null fallback.
        }
      };
      const batches: (typeof asks)[] = [];
      for (let at = 0; at < asks.length; at += MAX_RESOLVE_BATCH) {
        batches.push(asks.slice(at, at + MAX_RESOLVE_BATCH));
      }
      await Promise.all(batches.map(ask));

      const rewritten = rewriteWikilinks(
        vaultId,
        markdown,
        map,
        assetMap,
        noteLinkMap,
      );

      if (!cancelled) {
        setState({
          resolved: rewritten,
          resolvedFor: markdown,
          revision,
          assets: assetMap,
        });
      }
    })();

    return () => {
      cancelled = true;
    };
  }, [vaultId, markdown, noteRelativePath, revision]);

  return state;
}

/**
 * Which note each wikilink target in `targets` names, by the server's title,
 * alias and path rules, the way the reading view resolves them (#544). Shares
 * the reading view's cache, so toggling between the editor and Reading view
 * asks nothing twice. A target the server answers with no note is remembered
 * as missing; one a failed request left unanswered resolves to `null` now and
 * is asked again next time.
 */
export async function resolveNoteTargets(
  vaultId: VaultId,
  noteRelativePath: string,
  targets: string[],
): Promise<Map<string, ResolvedWikilink | null>> {
  const unique = [...new Set(targets.filter((target) => target.length > 0))];
  const { found, missing } = fromCache(resolveCache, unique, (target) =>
    pathCacheKey(vaultId, noteRelativePath, target),
  );
  if (missing.length === 0) {
    return found;
  }
  const asked = serverTargets(missing, noteRelativePath);
  try {
    const res = await apiFetch(
      `/api/v1/vaults/${encodeURIComponent(vaultId)}/resolve-batch`,
      {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({
          targets: asked.sent,
          asset_targets: [],
          ...(asked.own !== null && {
            note_link_targets: [asked.own.link],
          }),
          note_path: noteRelativePath,
        }),
      },
    );
    if (res.ok) {
      const json = (await res.json()) as VaultResolveBatchResponse;
      const answers = [
        ...json.results.map((result) => ({
          result,
          targets: asked.writtenAs(result.target),
        })),
        ...(json.note_link_results ?? []).map((result) => ({
          result,
          targets: result.target === asked.own?.link ? asked.own.parts : [],
        })),
      ];
      for (const { result, targets: answered } of answers) {
        const resolved = result.slug
          ? { slug: result.slug, archived: result.archived }
          : null;
        for (const target of answered) {
          found.set(target, resolved);
          resolveCache.set(
            pathCacheKey(vaultId, noteRelativePath, target),
            resolved,
          );
        }
      }
    }
  } catch {
    // Unanswered targets stay null below.
  }
  for (const target of missing) {
    if (!found.has(target)) {
      found.set(target, null);
    }
  }
  return found;
}

/**
 * The note `link` names from the note at `noteRelativePath`: `null` when the
 * server says none does, `undefined` when it could not be asked. A link
 * remembered as missing is asked about again, since its note may have appeared
 * since. The two empty answers are kept apart because only the first is a
 * reason to offer a new note (#851).
 */
export async function findLinkedNote(
  vaultId: VaultId,
  noteRelativePath: string,
  link: NoteLinkRef,
): Promise<ResolvedWikilink | null | undefined> {
  if (link.form === "wikilink") {
    const key = pathCacheKey(vaultId, noteRelativePath, link.target);
    if (resolveCache.get(key) === null) {
      resolveCache.delete(key);
    }
    await resolveNoteTargets(vaultId, noteRelativePath, [link.target]);
    // The cache holds the server's answers only; the map above says `null`
    // for a failed request too.
    return resolveCache.get(key);
  }
  const rawPath = noteLinkTarget(link.target)?.rawPath;
  if (rawPath === undefined) {
    return null;
  }
  const key = pathCacheKey(vaultId, noteRelativePath, rawPath);
  const known = noteLinkResolveCache.get(key);
  if (known) {
    return known;
  }
  const answer = await askNoteLink(vaultId, noteRelativePath, rawPath);
  if (answer !== undefined) {
    noteLinkResolveCache.set(key, answer);
  }
  return answer;
}

/** Whether the server has said that `link` names no note. False for a link it
 * has not been asked about, such as one still being typed. */
export function isKnownMissing(
  vaultId: VaultId,
  noteRelativePath: string,
  link: NoteLinkRef,
): boolean {
  const cache = link.form === "wikilink" ? resolveCache : noteLinkResolveCache;
  const target =
    link.form === "wikilink"
      ? link.target
      : noteLinkTarget(link.target)?.rawPath;
  return (
    target !== undefined &&
    cache.get(pathCacheKey(vaultId, noteRelativePath, target)) === null
  );
}

/** The anchor `link` lands on, without its `#`; empty for the note itself. */
export function noteLinkAnchor(link: NoteLinkRef): string {
  return link.form === "wikilink"
    ? wikilinkAnchor(link.target)
    : markdownAnchor(noteLinkTarget(link.target)?.anchor ?? "");
}

function markdownAnchor(written: string): string {
  return written ? fragmentAnchor(decodePercent(written)) : "";
}

/** The server's answer for one Markdown note link, or `undefined` when it
 * could not be asked. */
async function askNoteLink(
  vaultId: VaultId,
  noteRelativePath: string,
  target: string,
): Promise<ResolvedWikilink | null | undefined> {
  try {
    const res = await apiFetch(
      `/api/v1/vaults/${encodeURIComponent(vaultId)}/resolve-batch`,
      {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({
          targets: [],
          asset_targets: [],
          note_link_targets: [target],
          note_path: noteRelativePath,
        }),
      },
    );
    if (!res.ok) {
      return undefined;
    }
    const json = (await res.json()) as VaultResolveBatchResponse;
    const hit = json.note_link_results?.find(
      (result) => result.target === target,
    );
    return hit
      ? hit.slug
        ? { slug: hit.slug, archived: hit.archived }
        : null
      : undefined;
  } catch {
    return undefined;
  }
}

/**
 * The href for one embed target as the reading view would draw it now
 * (#544): the server's path when `useResolvedWikilinks` has already asked
 * for it from this note, else the note-relative reading. The live editor's
 * widgets ask this, and ask again once the hook's batch lands. `form` says how
 * `rawTarget` is written: a Markdown path is decoded, a wikilink's is not.
 */
export function cachedAssetHref(
  vaultId: VaultId,
  rawTarget: string,
  noteRelativePath: string,
  form: NoteLinkRef["form"],
): string {
  const resolvedPath = (path: string) =>
    assetResolveCache.get(pathCacheKey(vaultId, noteRelativePath, path)) ??
    null;
  if (form === "markdown") {
    return markdownAssetHref(
      vaultId,
      rawTarget,
      noteRelativePath,
      resolvedPath,
    );
  }
  const [pathPart] = splitPathSuffix(rawTarget);
  const resolved = resolvedPath(pathPart);
  return assetHref(
    vaultId,
    rawTarget,
    noteRelativePath,
    new Map([[pathPart, resolved]]),
  );
}

/**
 * The slug of the note at exactly `relativePath` (as a note read spells it,
 * without `.md`), `null` when no note is there, or `undefined` when the server
 * could not be asked (#627). Asked as a root-anchored Markdown note link,
 * which resolves by path alone, never by a same-named note's title. Uncached:
 * it is asked right after a slug changed hands.
 */
export async function findNoteAtPath(
  vaultId: VaultId,
  relativePath: string,
): Promise<string | null | undefined> {
  const hit = await askNoteLink(
    vaultId,
    relativePath,
    rootNoteLink(relativePath),
  );
  return hit ? hit.slug : hit;
}

/**
 * Which file each of `targets` names from the note at `noteRelativePath`, by
 * the server's attachment resolution. Uncached: it is asked once per insert,
 * about a file that may have only just been uploaded.
 */
export async function resolveAssetTargets(
  vaultId: VaultId,
  noteRelativePath: string,
  targets: string[],
): Promise<Map<string, string | null>> {
  const res = await apiFetch(
    `/api/v1/vaults/${encodeURIComponent(vaultId)}/resolve-batch`,
    {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({
        targets: [],
        asset_targets: targets,
        note_path: noteRelativePath,
      }),
    },
  );
  const resolved = new Map<string, string | null>();
  if (res.ok) {
    const json = (await res.json()) as VaultResolveBatchResponse;
    for (const result of json.asset_results ?? []) {
      resolved.set(result.target, result.path);
    }
  }
  return resolved;
}

export function resolveAssetHref(
  vaultId: VaultId,
  rawTarget: string,
  noteRelativePath: string,
): string {
  if (/^(https?:|data:|blob:)/i.test(rawTarget) || rawTarget.startsWith("/")) {
    return rawTarget;
  }

  const [pathPart, suffix] = splitPathSuffix(rawTarget);
  return (
    noteFolderHref(vaultId, pathPart, suffix, noteRelativePath) ?? rawTarget
  );
}

/**
 * The href of the file a Markdown destination names, as written or as the
 * Markdown parser hands it on: the server's path when `resolvedPath` has one
 * for the decoded path, else the path read from the note's own folder. An
 * external or already routed address is returned as it is.
 */
export function markdownAssetHref(
  vaultId: VaultId,
  raw: string,
  noteRelativePath: string,
  resolvedPath: (path: string) => string | null | undefined,
): string {
  const readings = markdownFileReadings(raw);
  for (const { path, suffix } of readings) {
    const found = resolvedPath(path);
    if (found) {
      return assetUrl(vaultId, found, suffix);
    }
  }
  if (readings.length === 0 || raw.startsWith("/")) {
    return raw;
  }
  const [{ path, suffix }] = readings;
  return noteFolderHref(vaultId, path, suffix, noteRelativePath) ?? raw;
}

/** The route serving `path` read from the note's own folder, or `null` when it
 * names no file there. */
function noteFolderHref(
  vaultId: VaultId,
  path: string,
  suffix: string,
  noteRelativePath: string,
): string | null {
  const normalized = normalizeRelativePath(dirname(noteRelativePath), path);
  return normalized ? assetUrl(vaultId, normalized, suffix) : null;
}

/**
 * The href for one wikilink asset target.
 *
 * Prefers the path the server resolved for it, which is what makes Obsidian's
 * bare-filename embeds work from a note that is not the attachment's sibling
 * (#158). Falls back to the note-relative reading when nothing resolved, so a
 * target the server has not answered for yet — the first render of a note,
 * before the batch returns — renders exactly as it did before.
 */
function assetHref(
  vaultId: VaultId,
  rawTarget: string,
  noteRelativePath: string,
  resolvedAssets: Map<string, string | null>,
): string {
  // Keyed by the path part, the way the target is sent for resolution: the
  // suffix rides along from the written target instead, because `#page=3` on a
  // PDF embed addresses the viewer rather than the file.
  const [pathPart, suffix] = splitPathSuffix(rawTarget);
  const resolvedPath = resolvedAssets.get(pathPart);
  if (!resolvedPath) {
    return resolveAssetHref(vaultId, rawTarget, noteRelativePath);
  }
  return assetUrl(vaultId, resolvedPath, suffix);
}

/** The route serving the Vault file at `vaultPath`. */
function assetUrl(vaultId: VaultId, vaultPath: string, suffix: string): string {
  const encoded = vaultPath.split("/").map(encodeURIComponent).join("/");
  return withAccessToken(
    `/api/v1/vaults/${encodeURIComponent(vaultId)}/assets/${encoded}${suffix}`,
  );
}

/**
 * Whether an embed's path reads as a note rather than a file: a `.md` path,
 * or a last segment with no extension, the way Obsidian reads
 * `![[Other note]]`.
 */
function isNoteEmbedTarget(pathPart: string): boolean {
  const name = pathPart.replace(/\\/g, "/").split("/").pop() ?? "";
  return /\.md$/i.test(name) || !/\.[A-Za-z0-9]+$/.test(name);
}

function isPdfAssetTarget(target: string): boolean {
  return splitPathSuffix(target)[0].toLowerCase().endsWith(".pdf");
}

/** Whether a target names an Obsidian canvas, which is served as a download. */
function isCanvasAssetTarget(target: string): boolean {
  return splitPathSuffix(target)[0].toLowerCase().endsWith(".canvas");
}

function splitPathSuffix(input: string): [string, string] {
  const markerIndex = input.search(/[?#]/);
  if (markerIndex < 0) {
    return [input, ""];
  }
  return [input.slice(0, markerIndex), input.slice(markerIndex)];
}

function dirname(relativePath: string): string {
  const parts = relativePath.split("/").filter((part) => part.length > 0);
  parts.pop();
  return parts.join("/");
}

/**
 * The anchor a wikilink target lands on, without its `#`: a heading's for
 * `Note#Heading`, a block's for `Note#^id` or `Note^id` (#578), empty for the
 * note itself.
 */
export function wikilinkAnchor(target: string): string {
  const hashIdx = target.indexOf("#");
  if (hashIdx >= 0) {
    return fragmentAnchor(target.slice(hashIdx + 1));
  }
  const caretIdx = target.indexOf("^");
  if (caretIdx >= 0) {
    return blockAnchorId(target.slice(caretIdx + 1).trim());
  }
  return "";
}

function wikilinkDisplayLabel(
  body: string,
  fallbackLabel: string,
  archived: boolean,
): string {
  if (body.includes("|") || archived) {
    return fallbackLabel;
  }
  const parts = fallbackLabel.replace(/\\/g, "/").split("/").filter(Boolean);
  return parts[parts.length - 1] ?? fallbackLabel;
}

function normalizeRelativePath(baseDir: string, target: string): string {
  const targetParts = target.replace(/\\/g, "/").split("/");
  const initial = baseDir ? baseDir.split("/").filter(Boolean) : [];
  const stack = [...initial];

  for (const part of targetParts) {
    if (!part || part === ".") {
      continue;
    }
    if (part === "..") {
      if (stack.length > 0) {
        stack.pop();
      }
      continue;
    }
    stack.push(part);
  }

  return stack.join("/");
}
