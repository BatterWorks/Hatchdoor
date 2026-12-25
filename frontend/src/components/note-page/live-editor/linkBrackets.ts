// Which brackets of a note are a link, as Reading has it (#1004).
//
// `[text][label]`, `[label][]` and `[label]` are links only where the note
// defines the label. CodeMirror's Markdown parser never looks, so it took the
// `[1][x]` of `[1][x](Note.md)` for the link and lost the one behind it, and
// drew every word in brackets as a link. Here a bracket that makes no link is
// handed back to it as text.
//
// A definition can stand anywhere in the note, and the parser reads only what
// changed since the last time. So the note's definitions are read before each
// parse, and the whole note is parsed again when they are others than before.

import { markdown, markdownLanguage } from "@codemirror/lang-markdown";
import type { LanguageSupport } from "@codemirror/language";
import type { Input, PartialParse, Tree, TreeFragment } from "@lezer/common";
import type {
  InlineContext,
  MarkdownConfig,
  MarkdownParser,
} from "@lezer/markdown";

import { WIKILINK_OPEN } from "../../../lib/markdown";

/** Labels are the same whatever their case and the white space in them. Both
 * cases, as the parser of Reading does: some letters differ in one alone. */
export const flatLabel = (label: string) =>
  label
    .replace(/[ \t\r\n]+/g, " ")
    .replace(/^ | $/g, "")
    .toLowerCase()
    .toUpperCase();

type Labels = { has: (flatLabel: string) => boolean };

/** The labels a note defines. */
type Defined = { links: Labels; footnotes: Labels };

/** With a key that is the same for the same labels. */
type DefinedInNote = Defined & { key: string };

const NOTHING: DefinedInNote = {
  links: new Set(),
  footnotes: new Set(),
  key: "",
};

/** A line that may be a definition. A label can begin on the line before. */
const MAY_DEFINE = /\]:/;
const FOOTNOTE = /^[ \t>*+\-\d.)]*\[\^([^\]\s]+)\]:/gm;

/** Finds the blocks of a note and reads none of their text, which takes most of
 * the time. */
const blockParser = (markdownLanguage.parser as MarkdownParser).configure({
  remove: [
    "Escape",
    "Entity",
    "InlineCode",
    "HTMLTag",
    "Emphasis",
    "HardBreak",
    "Link",
    "Image",
    "LinkEnd",
    "Autolink",
    "Strikethrough",
    "Subscript",
    "Superscript",
    "Emoji",
  ],
});

function definedIn(text: string): DefinedInNote {
  if (!MAY_DEFINE.test(text)) {
    return NOTHING;
  }
  const links = new Set<string>();
  blockParser.parse(text).iterate({
    enter: ({ name, node }) => {
      if (name === "LinkReference") {
        const label = node.getChild("LinkLabel");
        const written = label ? text.slice(label.from + 1, label.to - 1) : "";
        if (written && !written.startsWith("^")) {
          links.add(flatLabel(written));
        }
      }
      return !/^(?:LinkReference|Paragraph|Table|.*Heading\d|.*Code)$/.test(
        name,
      );
    },
  });
  const footnotes = new Set(
    Array.from(text.matchAll(FOOTNOTE), ([, label]) => flatLabel(label)),
  );
  const key = JSON.stringify([[...links].sort(), [...footnotes].sort()]);
  return { links, footnotes, key };
}

/** The parser's own record of a `[` or `![` that nothing has closed yet. It
 * takes one with no `side` for text. */
type Opener = {
  type: { resolve?: string };
  from: number;
  to: number;
  side: number;
};

/** From the first one on. */
function openersIn(cx: InlineContext): Opener[] {
  const { parts } = cx as unknown as { parts: readonly unknown[] };
  return parts
    .map((_part, index) => cx.getDelimiterAt(index) as Opener | null)
    .filter(
      (part): part is Opener =>
        // Emphasis and the like name the node they make.
        part !== null && !part.type.resolve,
    );
}

/** Make text of the brackets around the link that begins here: links do not
 * nest, and the inner one counts. A picture can hold one. */
export function endLinksAround(cx: InlineContext): void {
  for (const opener of openersIn(cx)) {
    if (opener.to - opener.from === 1) {
      opener.side = 0;
    }
  }
}

const LABEL = /^\[((?:\\[^]|[^\\[\]])*)\]/;
const WIKILINK = new RegExp(`^${WIKILINK_OPEN}`);
/** What the brackets of `![[file]]` hold. */
const EMBEDDED = /^\[[^\]\r\n]+\]$/;
const ANGLE = /^<(?:\\[^\n]|[^\\<>\n])*>/;
const TITLE =
  /^(?:"(?:\\[^]|[^\\"])*"|'(?:\\[^]|[^\\'])*'|\((?:\\[^]|[^\\()])*\))/;
/** The parser's own idea of a space: a file name can hold the others. */
const SPACE = /^[ \t\r\n]*/;
const IS_SPACE = /[ \t\r\n]/;

/** Whether `text` begins with `(address "title")`. */
function opensWithAddress(text: string): boolean {
  const skip = (from: number, pattern: RegExp) =>
    from + (pattern.exec(text.slice(from))?.[0].length ?? 0);
  if (!text.startsWith("(")) {
    return false;
  }
  const start = skip(1, SPACE);
  let at = start;
  if (text[at] === "<") {
    at = skip(at, ANGLE);
    if (at === start) {
      return false;
    }
  } else {
    let depth = 0;
    for (; at < text.length && !IS_SPACE.test(text[at]); at += 1) {
      if (text[at] === "\\") {
        at += 1;
      } else if (text[at] === "(") {
        depth += 1;
      } else if (text[at] === ")" && (depth -= 1) < 0) {
        break;
      }
    }
    if (depth > 0) {
      return false;
    }
  }
  const spaced = skip(at, SPACE);
  if (spaced > at) {
    at = skip(skip(spaced, TITLE), SPACE);
  }
  return text[at] === ")";
}

/** Whether the bracket that closes at `close` and began at `opened` makes a
 * link or a picture. */
function makesLink(
  cx: InlineContext,
  opened: number,
  close: number,
  defined: Defined,
): boolean {
  const inside = cx.slice(opened, close);
  const next = cx.slice(close + 1, close + 2);
  if (cx.slice(opened - 2, opened) === "![" && EMBEDDED.test(inside)) {
    // The parser knows no embed and takes it for a picture, which hides it
    // where the file is drawn.
    return true;
  }
  if (
    inside.startsWith("^") &&
    defined.footnotes.has(flatLabel(inside.slice(1)))
  ) {
    // A footnote's mark, drawn as the parser draws it. What follows is no part
    // of it.
    return next !== "(" && next !== "[";
  }
  let label = inside;
  if (next === "(" || next === "[") {
    const rest = cx.slice(close + 1, cx.end);
    if (opensWithAddress(rest)) {
      return true;
    }
    const written = LABEL.exec(rest);
    if (written) {
      label = written[1] || inside;
    } else if (next === "[" && !WIKILINK.test(rest)) {
      return false;
    }
  }
  return defined.links.has(flatLabel(label));
}

/** Has the parser take for text the brackets that make no link with what
 * `defined` holds at the time. */
export function linkBrackets(defined: () => Defined): MarkdownConfig {
  return {
    parseInline: [
      {
        name: "LinkBracket",
        before: "LinkEnd",
        parse(cx, next, pos) {
          if (next === "]".charCodeAt(0)) {
            const opener = openersIn(cx).at(-1);
            if (opener?.side && !makesLink(cx, opener.to, pos, defined())) {
              opener.side = 0;
            }
          }
          return -1;
        },
      },
    ],
  };
}

/** The Markdown of a note, GitHub-flavored to match Reading's, with `syntax` on
 * top. */
export function noteMarkdown(syntax: MarkdownConfig[]): LanguageSupport {
  // What each tree was read with. A tree read with other definitions is of no
  // use to the next parse.
  const readWith = new WeakMap<Tree, string>();
  let current = NOTHING;
  let last = { text: "", defined: NOTHING };

  const wrap = (
    inner: PartialParse,
    input: Input,
    fragments: readonly TreeFragment[],
    ranges: readonly { from: number; to: number }[],
  ): PartialParse => {
    const text = input.read(0, input.length);
    if (last.text !== text) {
      last = { text, defined: definedIn(text) };
    }
    const { defined } = last;
    const usable = fragments.filter(
      ({ tree }) => readWith.get(tree) === defined.key,
    );
    if (usable.length < fragments.length) {
      return support.language.parser.startParse(input, usable, ranges);
    }
    return {
      advance: () => {
        current = defined;
        const tree = inner.advance();
        if (tree) {
          readWith.set(tree, defined.key);
        }
        return tree;
      },
      get parsedPos() {
        return inner.parsedPos;
      },
      get stoppedAt() {
        return inner.stoppedAt;
      },
      stopAt: (pos) => inner.stopAt(pos),
    };
  };

  const support = markdown({
    base: markdownLanguage,
    extensions: [{ wrap }, linkBrackets(() => current), ...syntax],
  });
  return support;
}
