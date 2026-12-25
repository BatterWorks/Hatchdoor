// The tree a note's Markdown is drawn from, and what in it is text to leave
// alone.

import type { Nodes, Root } from "mdast";
import {
  fromMarkdown,
  type CompileContext,
  type Extension as FromMarkdownExtension,
} from "mdast-util-from-markdown";
import type {
  Extension as MicromarkExtension,
  Token,
} from "micromark-util-types";
import { unified, type Processor } from "unified";

import { NOTE_SYNTAX_PLUGINS } from "../../lib/markdownSyntax";

/** remark-parse, built on the parser the syntax plugins already extend, so a
 * tree read here is the tree the renderer reads. */
function remarkParseNote(this: Processor) {
  // remark-parse reads these two lists; the syntax plugins fill them.
  const data = this.data() as {
    micromarkExtensions?: MicromarkExtension[];
    fromMarkdownExtensions?: FromMarkdownExtension[];
  };
  this.parser = (document: string) =>
    fromMarkdown(document, {
      extensions: data.micromarkExtensions ?? [],
      mdastExtensions: [
        ...(data.fromMarkdownExtensions ?? []),
        destinationsFromMarkdown,
      ],
    });
}

declare module "mdast" {
  interface LinkData {
    destination?: WrittenDestination;
  }
  interface DefinitionData {
    destination?: WrittenDestination;
  }
}

/** Where a destination stands in the parsed text, `<` and `>` excluded. */
type WrittenDestination = Span & { angle: boolean };

/** Notes on each link and definition where its destination stands, which the
 * tree does not say by itself. */
const destinationsFromMarkdown: FromMarkdownExtension = {
  enter: {
    resourceDestinationLiteral: noteAngleDestination,
    resourceDestinationRaw: notePlainDestination,
    definitionDestinationLiteral: noteAngleDestination,
    definitionDestinationRaw: notePlainDestination,
  },
};

function noteAngleDestination(this: CompileContext, token: Token) {
  noteDestination(this, {
    start: token.start.offset + 1,
    end: token.end.offset - 1,
    angle: true,
  });
}

function notePlainDestination(this: CompileContext, token: Token) {
  noteDestination(this, {
    start: token.start.offset,
    end: token.end.offset,
    angle: false,
  });
}

function noteDestination(
  context: CompileContext,
  destination: WrittenDestination,
) {
  // Text being gathered lies on the stack above the node it belongs to.
  const node = context.stack.findLast(
    ({ type }) => type === "link" || type === "image" || type === "definition",
  );
  if (node?.type === "link" || node?.type === "definition") {
    node.data = { ...node.data, destination };
  }
}

function noteProcessor(): Processor {
  return unified()
    .use(remarkParseNote)
    .use(NOTE_SYNTAX_PLUGINS) as unknown as Processor;
}

/** The tree the renderer draws `markdown` from. */
export function parseNoteTree(markdown: string): Root {
  const processor = noteProcessor();
  return processor.runSync(processor.parse(markdown)) as Root;
}

/**
 * Every wikilink and embed: the `!`, then what stands between the brackets.
 *
 * The character class must exclude newlines. Without that, an unclosed [[
 * matches forward to the next ]] anywhere in the note and the replacement
 * collapses every line between them, so the rendered body has fewer lines than
 * the source and every block below it is misaddressed. A dangling [[ is
 * exactly what the wikilink autocomplete leaves behind mid-typing. Obsidian
 * does not support multi-line wikilinks either.
 */
export const WIKILINK_PATTERN = /(!?)\[\[([^\]\r\n]+)\]\]/g;

/** A stretch of a note, by offset. */
type Span = { start: number; end: number };

/** What the parser makes of a note's text, for whoever changes that text before
 * it is drawn. */
export type NoteSpans = {
  /** The stretch the page shows as it is written, code, math and HTML, that
   * holds `offset`. A `cell` sits in a table, where `|` ends it. */
  shownAsWritten: (offset: number) => { cell: boolean } | undefined;
  /** The destination of every link and link definition, in order, without the
   * `<` and `>` that `angle` records. Pictures are left out. */
  destinations: (Span & { angle: boolean })[];
  /** Whether the note holds a link definition, used or not. */
  hasDefinition: boolean;
};

const SHOWN_AS_WRITTEN = new Set([
  "code",
  "inlineCode",
  "math",
  "inlineMath",
  "html",
]);

/** Text without either has no Markdown link to find, */
const MAY_HOLD_MARKDOWN_LINK = /\]\(|\]:/;

/** and a wikilink only has to be looked at where one of these can make it code.
 * That spares most notes a second parse. */
const MAY_HOLD_CODE = /[`~$<\t]| {4}/;

let lastRead: { markdown: string; spans: NoteSpans } | undefined;

/** Remembers its last answer: a note's links are looked for and then rewritten
 * in the same text. */
export function readNoteSpans(markdown: string): NoteSpans {
  if (lastRead?.markdown !== markdown) {
    lastRead = { markdown, spans: spansOf(markdown) };
  }
  return lastRead.spans;
}

function spansOf(markdown: string): NoteSpans {
  // The parser skips a byte order mark and does not count it.
  const lead = markdown.startsWith("\uFEFF") ? 1 : 0;
  const spans: (Span & { cell: boolean })[] = [];
  const destinations: NoteSpans["destinations"] = [];
  let hasDefinition = false;
  const visit = (node: Nodes, inCell: boolean) => {
    const start = node.position?.start.offset;
    const end = node.position?.end.offset;
    const cell = inCell || node.type === "tableCell";
    if (start !== undefined && end !== undefined) {
      if (SHOWN_AS_WRITTEN.has(node.type)) {
        spans.push({ start: start + lead, end: end + lead, cell });
      }
    }
    if (node.type === "link" || node.type === "definition") {
      const written = node.data?.destination;
      if (written) {
        destinations.push({
          start: written.start + lead,
          end: written.end + lead,
          angle: written.angle,
        });
      }
    }
    if (node.type === "definition") {
      hasDefinition = true;
    }
    if ("children" in node) {
      node.children.forEach((child) => visit(child, cell));
    }
  };
  if (
    MAY_HOLD_MARKDOWN_LINK.test(markdown) ||
    (markdown.includes("[[") && MAY_HOLD_CODE.test(markdown))
  ) {
    // A wikilink is one word here: once it is replaced, a backtick or a `|` in
    // it no longer counts for what surrounds it.
    const text = markdown.replace(WIKILINK_PATTERN, (link) =>
      "x".repeat(link.length),
    );
    visit(noteProcessor().parse(text) as Root, false);
  }
  return {
    shownAsWritten: (offset) =>
      spans.find((span) => span.start <= offset && offset < span.end),
    destinations,
    hasDefinition,
  };
}
