// Links to notes that do not exist (#851): how the Reading view carries one to
// its renderer, and which new note one asks for.

import { createContext } from "react";

import { parseWikilinkTarget } from "../../lib/markdown";
import { decodeLinkPath, decodePercent, noteLinkTarget } from "./markdownLinks";

/** A link to a note, its target as written: what a wikilink holds before any
 * `|`, or a Markdown link's destination. The two are resolved by different
 * rules, so the form goes with the target. */
export type NoteLinkRef = { form: "wikilink" | "markdown"; target: string };

/** Where the New note dialog starts when a link opened it. */
export type NewNoteFromLink = { folder: string; name: string };

/**
 * Opens a missing link written in the note at `notePath`, or `null` where a
 * missing link offers nothing: a Vault that takes no writes, a demo instance,
 * the Source view's preview.
 */
export const MissingLinkContext = createContext<
  ((link: NoteLinkRef, notePath: string) => void) | null
>(null);

const MISSING_PREFIX = "/__missing__/";
const MARKDOWN_SUFFIX = "?markdown";

// A target ending like this names a file, not a note: what the server serves
// as an attachment, and the other files a Vault commonly holds. A list, because
// a dot alone says nothing: `[[Node.js]]` and `[[Release 2.8]]` are notes.
const FILE_NAME =
  /\.(?:png|jpe?g|gif|webp|svg|avif|bmp|heic|heif|ico|psd|tiff?|pdf|canvas|base|mp3|m4a|aac|wav|ogg|opus|flac|3gp|mp4|m4v|mov|avi|mkv|webm|ogv|docx?|xlsx?|pptx?|odt|ods|odp|rtf|txt|csv|json|ya?ml|xml|html?|zip|7z|rar|tar|t?gz|epub)$/i;

/** Whether a wikilink target names a file rather than a note. */
export function isFileTarget(target: string): boolean {
  return FILE_NAME.test(target.split(/[#^]/, 1)[0].trim());
}

/** The address `rewriteWikilinks` gives a link that names no note. */
export function missingNoteHref(link: NoteLinkRef): string {
  // Parentheses too: one without its pair would end the Markdown link early.
  const target = encodeURIComponent(link.target)
    .replace(/\(/g, "%28")
    .replace(/\)/g, "%29");
  return `${MISSING_PREFIX}${target}${link.form === "markdown" ? MARKDOWN_SUFFIX : ""}`;
}

export function parseMissingNoteHref(
  href: string | undefined,
): NoteLinkRef | null {
  if (!href?.startsWith(MISSING_PREFIX)) {
    return null;
  }
  const rest = href.slice(MISSING_PREFIX.length);
  return rest.endsWith(MARKDOWN_SUFFIX)
    ? {
        form: "markdown",
        target: decodePercent(rest.slice(0, -MARKDOWN_SUFFIX.length)),
      }
    : { form: "wikilink", target: decodePercent(rest) };
}

/**
 * The note a missing link asks for, or `null` when it asks for none: it names
 * a file, only a place in its own note, or a path outside the Vault.
 *
 * `folders` are the Vault's folders. The folder a link names is looked up
 * among them the way the server looks for the note (`resolve_wikilink_match`
 * and `resolve_path_ladder`), so the new note lands where the link reaches it,
 * and is taken as written when the Vault has none like it.
 */
export function newNoteFromLink(
  link: NoteLinkRef,
  notePath: string,
  folders: string[],
): NewNoteFromLink | null {
  const noteFolder = parentFolder(notePath);
  const path = linkPath(link);
  const cut = path.lastIndexOf("/");
  const file = path.slice(cut + 1).trim();
  const name = file.replace(/\.md$/i, "").trim();
  if (!name || name === "." || name === ".." || isFileTarget(file)) {
    return null;
  }
  if (cut < 0) {
    return { folder: noteFolder, name };
  }
  const written = path.slice(0, cut);
  const folder =
    link.form === "markdown"
      ? markdownFolder(written, noteFolder, folders)
      : wikilinkFolder(written, noteFolder, folders);
  return folder === null ? null : { folder, name };
}

/** The path a link names: decoded, with `/` between folders. */
function linkPath(link: NoteLinkRef): string {
  if (link.form === "markdown") {
    const target = noteLinkTarget(link.target);
    return target
      ? decodeLinkPath(target.rawPath).trim().replace(/\\/g, "/")
      : "";
  }
  return parseWikilinkTarget(link.target)
    .target.split(/[#^]/, 1)[0]
    .trim()
    .replace(/\\/g, "/");
}

// `written` is empty for a leading `/` alone, which names the Vault root.
function wikilinkFolder(
  written: string,
  noteFolder: string,
  folders: string[],
): string {
  if (written.split("/").some((part) => part === "." || part === "..")) {
    // The server reads no `..` in a wikilink and finds the note by its name
    // wherever it is, so this is only the place its author meant.
    const meant = joinPath(noteFolder, written) ?? noteFolder;
    return findFolder(meant, folders) ?? meant;
  }
  const folder = joinPath("", written) ?? "";
  const existing = findFolder(folder, folders);
  if (existing !== undefined || written.startsWith("/") || !folder) {
    return existing ?? folder;
  }
  const tail = `/${fold(folder)}`;
  const [nearest] = folders
    .filter((candidate) => fold(candidate).endsWith(tail))
    .sort(
      (left, right) =>
        folderDistance(noteFolder, left) - folderDistance(noteFolder, right),
    );
  return nearest ?? folder;
}

function markdownFolder(
  written: string,
  noteFolder: string,
  folders: string[],
): string | null {
  const fromRoot = joinPath("", written);
  if (written === "" || written.startsWith("/")) {
    return fromRoot === null
      ? null
      : (findFolder(fromRoot, folders) ?? fromRoot);
  }
  const fromNote = joinPath(noteFolder, written);
  if (fromNote === null) {
    return null;
  }
  return (
    findFolder(fromNote, folders) ??
    (fromRoot === null ? undefined : findFolder(fromRoot, folders)) ??
    fromNote
  );
}

/** The Vault's own spelling of `folder`; the server ignores case and Unicode
 * form when it follows a link. */
function findFolder(folder: string, folders: string[]): string | undefined {
  return folders.includes(folder)
    ? folder
    : folders.find((candidate) => fold(candidate) === fold(folder));
}

function fold(path: string): string {
  return path.normalize("NFC").toLowerCase();
}

function parentFolder(path: string): string {
  return path.slice(0, Math.max(0, path.lastIndexOf("/")));
}

/** `path` from `base` with `.` and `..` followed, or `null` outside the Vault. */
function joinPath(base: string, path: string): string | null {
  const parts = base.split("/").filter(Boolean);
  for (const part of path.split("/")) {
    if (part === "..") {
      if (parts.pop() === undefined) {
        return null;
      }
    } else if (part && part !== ".") {
      parts.push(part);
    }
  }
  return parts.join("/");
}

function folderDistance(from: string, to: string): number {
  const left = from.split("/").filter(Boolean);
  const right = to.split("/").filter(Boolean);
  let shared = 0;
  while (shared < left.length && left[shared] === right[shared]) {
    shared += 1;
  }
  return left.length + right.length - 2 * shared;
}
