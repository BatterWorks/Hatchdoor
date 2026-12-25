// Draws each image below the line that embeds it. The source line stays as
// written, so a Vault-relative path keeps pointing at the file; the widget is
// where the path is turned into the asset route the browser can load.
//
// Covers `![alt](path)`, `![alt][label]` and Obsidian's `![[path]]`, where the
// Markdown parser finds them: none in code or after a backslash. Other embeds
// (PDFs, notes) stay as source here and render in the reading view. A picture
// in a table is drawn in its cell (`tablePictures.ts`, #981).
//
// A state field rather than a view plugin: CodeMirror only accepts block
// widgets from a field, so the whole document is scanned on each change
// rather than the viewport. Images are rare enough per note for that to be
// cheap.

import {
  RangeSetBuilder,
  StateEffect,
  StateField,
  type EditorState,
  type Extension,
} from "@codemirror/state";
import {
  Decoration,
  EditorView,
  WidgetType,
  type DecorationSet,
} from "@codemirror/view";

import type { SyntaxNode, Tree } from "@lezer/common";

import {
  isCanvasHref,
  isPdfHref,
  linkDestination,
  noteLinkTarget,
} from "../markdownLinks";
import type { NoteLinkRef } from "../missingLinks";
import { shownAsWritten, treeGrew, treeSoFar } from "./focusState";

/** Turns an attachment path as written into something the browser can load.
 * How it is written decides whether `%20` in it is a space. */
export type ResolveAssetSrc = (
  raw: string,
  form: NoteLinkRef["form"],
) => string;

/**
 * The page learnt where more embeds point (#544): the server's answers for
 * the note's attachments landed, so every embed is drawn again through the
 * resolver, which now knows them. The answers for its links land with them,
 * and `missingNoteLinks.ts` looks again on the same effect (#851).
 */
export const assetsResolved = StateEffect.define<void>();

const IMAGE_FILE = /\.(png|jpe?g|gif|webp|svg|avif|bmp)(?:[?#].*)?$/i;

/** Whether an embed target names an image this editor draws. */
export function isImageTarget(target: string): boolean {
  return IMAGE_FILE.test(target);
}
const WIKI_EMBED = /!\[\[([^\]|#]+)(?:#[^\]|]*)?(?:\|[^\]]*)?\]\]/g;

/** Labels are the same whatever their case and the white space in them. Both
 * cases, as the parser of Reading does: some letters differ in one alone. */
const flatLabel = (label: string) =>
  label.trim().replace(/\s+/g, " ").toLowerCase().toUpperCase();

/** Where each link label of the note leads, by the label. */
export type References = { get: (label: string) => string | undefined };

const referencesByTree = new WeakMap<Tree, References>();

/** The note's link definitions, `[label]: path`, as far as it is parsed. */
export function referencesIn(state: EditorState): References {
  const tree = treeSoFar(state);
  let references = referencesByTree.get(tree);
  if (!references) {
    const paths = new Map<string, string>();
    tree.iterate({
      enter: ({ name, node }) => {
        if (name === "LinkReference") {
          const label = node.getChild("LinkLabel");
          const url = node.getChild("URL");
          const key =
            label && flatLabel(state.sliceDoc(label.from + 1, label.to - 1));
          // The first one of a label counts.
          if (key && url && !paths.has(key)) {
            paths.set(key, linkDestination(state.sliceDoc(url.from, url.to)));
          }
        }
        // Definitions stand between paragraphs, never in one.
        return !/^(?:LinkReference|Paragraph|Table|.*Heading\d|.*Code)$/.test(
          name,
        );
      },
    });
    references = { get: (label) => paths.get(flatLabel(label)) };
    referencesByTree.set(tree, references);
  }
  return references;
}

/** Whether a Markdown path names what Reading draws as something else. */
const isFile = (path: string) =>
  isPdfHref(path) || isCanvasHref(path) || noteLinkTarget(path) !== null;

/** What an `Image` of the Markdown parser names, read with `written`. `null`
 * for brackets that are no picture, a label nothing defines, and a path to a
 * PDF, a canvas or a note. */
export function readMarkdownImage(
  image: SyntaxNode,
  written: (from: number, to: number) => string,
  references: References,
): { path: string; alt: string } | null {
  // The parser's own idea of the destination, so `<my photo.png>` and
  // `photo (1).png` are read whole. An address in the alt text is a `URL`
  // too, and comes first.
  const url = image.getChildren("URL").pop();
  const [open, close, paren] = image.getChildren("LinkMark");
  if (!open || !close) {
    return null;
  }
  const alt = written(open.to, close.from);
  // `![^1]` is an exclamation mark and a footnote, which this parser lacks.
  if (alt.startsWith("^")) {
    return null;
  }
  let path: string | undefined;
  if (url && url.from > close.from) {
    path = linkDestination(written(url.from, url.to));
  } else if (!paren) {
    // `![alt][label]`, `![label][]` and `![label]`.
    const label = image.getChild("LinkLabel");
    path = references.get(
      (label && written(label.from + 1, label.to - 1)) || alt,
    );
  }
  return path && !isFile(path) ? { path, alt } : null;
}

class ImageWidget extends WidgetType {
  readonly src: string;
  readonly alt: string;

  constructor(src: string, alt: string) {
    super();
    this.src = src;
    this.alt = alt;
  }

  eq(other: ImageWidget) {
    return other.src === this.src && other.alt === this.alt;
  }

  toDOM() {
    const figure = document.createElement("div");
    figure.className = "live-editor-image";
    const img = document.createElement("img");
    img.src = this.src;
    img.alt = this.alt;
    img.loading = "lazy";
    figure.appendChild(img);
    return figure;
  }

  ignoreEvent() {
    return false;
  }
}

function imagesIn(state: EditorState, resolve: ResolveAssetSrc): DecorationSet {
  const found: Array<{ at: number; src: string; alt: string }> = [];
  const tables: Array<{ from: number; to: number }> = [];
  const tree = treeSoFar(state);
  tree.iterate({
    enter: (node) => {
      if (node.name === "Table") {
        tables.push({ from: node.from, to: node.to });
        return false;
      }
      if (node.name !== "Image") {
        return;
      }
      const image = readMarkdownImage(
        node.node,
        (from, to) => state.sliceDoc(from, to),
        referencesIn(state),
      );
      if (image) {
        found.push({
          at: state.doc.lineAt(node.to).to,
          src: resolve(image.path, "markdown"),
          alt: image.alt,
        });
        // A picture in another's alt text is not drawn.
        return false;
      }
    },
  });
  for (let n = 1; n <= state.doc.lines; n += 1) {
    const line = state.doc.line(n);
    if (tables.some(({ from, to }) => from <= line.to && to >= line.from)) {
      continue;
    }
    for (const match of line.text.matchAll(WIKI_EMBED)) {
      const target = match[1].trim();
      if (
        IMAGE_FILE.test(target) &&
        !shownAsWritten(tree, line.from + match.index)
      ) {
        found.push({
          at: line.to,
          src: resolve(target, "wikilink"),
          alt: target,
        });
      }
    }
  }
  found.sort((a, b) => a.at - b.at);
  const builder = new RangeSetBuilder<Decoration>();
  for (const image of found) {
    builder.add(
      image.at,
      image.at,
      Decoration.widget({
        widget: new ImageWidget(image.src, image.alt),
        block: true,
        side: 1,
      }),
    );
  }
  return builder.finish();
}

export function imageWidgets(resolve: ResolveAssetSrc): Extension {
  return StateField.define<DecorationSet>({
    create: (state) => imagesIn(state, resolve),
    update: (value, tr) =>
      tr.docChanged ||
      tr.effects.some((effect) => effect.is(assetsResolved)) ||
      treeGrew(tr)
        ? imagesIn(tr.state, resolve)
        : value,
    provide: (field) => EditorView.decorations.from(field),
  });
}
